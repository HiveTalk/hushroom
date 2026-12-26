//! DropdownMenu matching `shadcn/ui` v4 (`registry/new-york-v4/ui/dropdown-menu.tsx`).
//!
//! Powered by [`anthos_primitives::Popper`], [`anthos_primitives::Controllable`], and
//! [`anthos_primitives::roving`] keyboard navigation.

use std::sync::Arc;

use anthos_base::resolve_viewport;
use anthos_core::{refine_style, ActiveTheme, StyledExt};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::roving::{move_index, nav_key, NavKey, Orientation};
use anthos_primitives::{child_id, slot_id, Align, Controllable, Popper, Side};
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, IntoElement, KeyDownEvent, MouseButton,
    RenderOnce, SharedString, StyleRefinement, Styled, Window,
};

pub enum DropdownMenuEntry {
    Item(DropdownMenuItem),
    Separator,
    Label(SharedString),
}

pub struct DropdownMenuItem {
    pub label: SharedString,
    pub icon: Option<Lucide>,
    pub shortcut: Option<SharedString>,
    pub destructive: bool,
    pub disabled: bool,
    pub on_click: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
}

impl DropdownMenuItem {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            shortcut: None,
            destructive: false,
            disabled: false,
            on_click: None,
        }
    }

    pub fn icon(mut self, icon: Lucide) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    pub fn destructive(mut self, destructive: bool) -> Self {
        self.destructive = destructive;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Arc::new(handler));
        self
    }
}

#[derive(IntoElement)]
pub struct DropdownMenu {
    id: ElementId,
    style: StyleRefinement,
    open: Option<bool>,
    align: Align,
    side: Side,
    trigger: Option<AnyElement>,
    entries: Vec<DropdownMenuEntry>,
    on_open_change: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
}

impl DropdownMenu {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            open: None,
            align: Align::Start,
            side: Side::Bottom,
            trigger: None,
            entries: Vec::new(),
            on_open_change: None,
        }
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    pub fn align(mut self, align: Align) -> Self {
        self.align = align;
        self
    }

    pub fn side(mut self, side: Side) -> Self {
        self.side = side;
        self
    }

    pub fn trigger(mut self, trigger: impl IntoElement) -> Self {
        self.trigger = Some(trigger.into_any_element());
        self
    }

    pub fn item(mut self, item: DropdownMenuItem) -> Self {
        self.entries.push(DropdownMenuEntry::Item(item));
        self
    }

    pub fn separator(mut self) -> Self {
        self.entries.push(DropdownMenuEntry::Separator);
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.entries.push(DropdownMenuEntry::Label(label.into()));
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

impl Styled for DropdownMenu {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for DropdownMenu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let touch = resolve_viewport(window, cx).touch_density.is_touch();
        let open_ctrl = Controllable::new(
            slot_id(&self.id, "open"),
            self.open,
            false,
            window,
            cx,
        );
        let is_open = open_ctrl.get();
        let emit_open = open_ctrl.emitter(self.on_open_change);

        let active_state = window.use_keyed_state(
            slot_id(&self.id, "active_idx"),
            cx,
            |_, _| None::<usize>,
        );
        let active_idx = *active_state.read(cx);

        let next_open = !is_open;
        let emit_trigger = emit_open.clone();
        let trigger_wrap = div()
            .id(slot_id(&self.id, "trigger"))
            .on_mouse_down(MouseButton::Left, move |_ev, win, app| {
                app.stop_propagation();
                emit_trigger(next_open, win, app);
            })
            .children(self.trigger);

        let menu_id = self.id.clone();
        let style = self.style;
        let entries = self.entries;
        let close_on_pick = emit_open.clone();

        Popper::new(self.id)
            .open(is_open)
            .side(self.side)
            .align(self.align)
            .side_offset(px(4.0))
            .priority(70)
            .on_open_change_arc(Some(emit_open))
            .trigger(trigger_wrap)
            .content(move |_win, _app| {
                let total = entries.len();
                let non_interactive: Vec<bool> = entries
                    .iter()
                    .map(|e| match e {
                        DropdownMenuEntry::Item(it) => it.disabled,
                        _ => true,
                    })
                    .collect();
                let item_actions: Vec<Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>> =
                    entries
                        .iter()
                        .map(|e| match e {
                            DropdownMenuEntry::Item(it) if !it.disabled => it.on_click.clone(),
                            _ => None,
                        })
                        .collect();

                let active_k = active_state.clone();
                let close_k = close_on_pick.clone();

                let panel = div()
                    .id(slot_id(&menu_id, "surface"))
                    .min_w(px(188.0))
                    .max_w(px(300.0))
                    .max_h(px(360.0))
                    .overflow_y_scroll()
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .flex()
                    .flex_col()
                    .p_1()
                    .surface_popover(&theme)
                    .on_key_down(move |ev: &KeyDownEvent, win, app| {
                        if let Some(intent) = nav_key(&ev.keystroke.key, Orientation::Vertical) {
                            match intent {
                                NavKey::Next | NavKey::Prev | NavKey::First | NavKey::Last => {
                                    if let Some(next_i) = move_index(
                                        active_idx,
                                        total,
                                        intent,
                                        true,
                                        |i| non_interactive.get(i).copied().unwrap_or(true),
                                    ) {
                                        app.stop_propagation();
                                        active_k.update(app, |cur, cx| {
                                            *cur = Some(next_i);
                                            cx.notify();
                                        });
                                    }
                                }
                                NavKey::Activate => {
                                    if let Some(cur) = active_idx {
                                        app.stop_propagation();
                                        if let Some(Some(cb)) = item_actions.get(cur) {
                                            cb(win, app);
                                        }
                                        close_k(false, win, app);
                                    }
                                }
                            }
                        }
                    })
                    .children(entries.into_iter().enumerate().map(|(idx, entry)| {
                        match entry {
                            DropdownMenuEntry::Separator => {
                                div().my_1().h_px().bg(theme.border).into_any_element()
                            }
                            DropdownMenuEntry::Label(l) => div()
                                .px_2()
                                .py_1p5()
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme.muted_foreground)
                                .child(l)
                                .into_any_element(),
                            DropdownMenuEntry::Item(item) => {
                                let item_click = item.on_click;
                                let close_click = close_on_pick.clone();
                                let is_active = active_idx == Some(idx);
                                let fg = if item.destructive {
                                    theme.destructive
                                } else {
                                    theme.popover_foreground
                                };

                                div()
                                    .id(child_id(&menu_id, "dd_item", idx))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px_2()
                                    .py_1p5()
                                    .when(touch, |d| d.min_h(px(44.0)))
                                    .rounded(theme.radius_sm())
                                    .gap_2()
                                    .text_sm()
                                    .text_color(fg)
                                    .when(is_active && !item.disabled, |d| {
                                        d.bg(theme.accent).text_color(theme.accent_foreground)
                                    })
                                    .when(!item.disabled, |d| {
                                        d.hover(|s| {
                                            s.bg(theme.accent).text_color(theme.accent_foreground)
                                        })
                                    })
                                    .when(item.disabled, |d| d.opacity(0.5).cursor_not_allowed())
                                    .when(!item.disabled, |this| {
                                        this.on_click(move |_ev, win, app| {
                                            if let Some(ref cb) = item_click {
                                                cb(win, app);
                                            }
                                            close_click(false, win, app);
                                        })
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .children(item.icon.map(|icon| {
                                                div()
                                                    .flex_shrink_0()
                                                    .child(Icon::new(icon).size(px(14.0)).color(fg))
                                            }))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .whitespace_nowrap()
                                                    .child(item.label),
                                            ),
                                    )
                                    .children(item.shortcut.map(|sc| {
                                        div()
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(sc)
                                    }))
                                    .into_any_element()
                            }
                        }
                    }));
                refine_style(panel, &style)
            })
    }
}
