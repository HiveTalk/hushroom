//! ContextMenu matching `shadcn/ui` v4 (`registry/new-york-v4/ui/context-menu.tsx`).
//!
//! Powered by [`anthos_primitives::PointPortal`] for collision-flipping right-click
//! cursor placement, [`anthos_primitives::Controllable`], and [`anthos_primitives::roving`].

use std::sync::Arc;

use anthos_base::resolve_viewport;
use anthos_core::{refine_style, ActiveTheme, StyledExt};
use anthos_icons::Icon;
use anthos_primitives::roving::{move_index, nav_key, NavKey, Orientation};
use anthos_primitives::{child_id, slot_id, Controllable, LongPress, PointPortal};
use gpui::{
    div, point, prelude::*, px, AnyElement, App, ElementId, IntoElement, KeyDownEvent, MouseButton,
    Pixels, Point, RenderOnce, SharedString, StyleRefinement, Styled, Window,
};

pub use crate::dropdown_menu::{DropdownMenuEntry, DropdownMenuItem};

#[derive(IntoElement)]
pub struct ContextMenu {
    id: ElementId,
    style: StyleRefinement,
    full_width: bool,
    open: Option<bool>,
    position: Option<Point<Pixels>>,
    trigger: Option<AnyElement>,
    entries: Vec<DropdownMenuEntry>,
    on_open_change: Option<Arc<dyn Fn(bool, Point<Pixels>, &mut Window, &mut App) + 'static>>,
}

impl ContextMenu {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            full_width: false,
            open: None,
            position: None,
            trigger: None,
            entries: Vec::new(),
            on_open_change: None,
        }
    }

    pub fn full_width(mut self, full_width: bool) -> Self {
        self.full_width = full_width;
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    pub fn position(mut self, position: Point<Pixels>) -> Self {
        self.position = Some(position);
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
        handler: impl Fn(bool, Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Arc::new(handler));
        self
    }
}

impl Styled for ContextMenu {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for ContextMenu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let touch = resolve_viewport(window, cx).touch_density.is_touch();
        let state = Controllable::new(
            slot_id(&self.id, "state"),
            self.open.map(|o| (o, self.position.unwrap_or_else(|| point(px(0.0), px(0.0))))),
            (false, point(px(0.0), px(0.0))),
            window,
            cx,
        );
        let (is_open, click_pos) = state.get();
        let setter = state.setter();
        let on_change = self.on_open_change;

        let active_state = window.use_keyed_state(
            slot_id(&self.id, "active_idx"),
            cx,
            |_, _| None::<usize>,
        );
        let active_idx = *active_state.read(cx);

        let set_ctx: Arc<dyn Fn(bool, Point<Pixels>, &mut Window, &mut App) + 'static> = Arc::new(
            move |open: bool, pos: Point<Pixels>, win: &mut Window, app: &mut App| {
                setter((open, pos), app);
                if let Some(ref cb) = on_change {
                    cb(open, pos, win, app);
                }
            },
        );

        let open_right_click = set_ctx.clone();
        let open_long_press = set_ctx.clone();
        let dismiss_portal: Arc<dyn Fn(bool, &mut Window, &mut App) + 'static> = {
            let set_ctx = set_ctx.clone();
            Arc::new(move |open: bool, win: &mut Window, app: &mut App| {
                set_ctx(open, click_pos, win, app);
            })
        };

        let menu_id = self.id.clone();
        let style = self.style;
        let entries = self.entries;
        let close_pick = dismiss_portal.clone();

        let root = div()
            .id(self.id.clone())
            .relative()
            .min_w_0()
            .max_w_full()
            .when(self.full_width, |d| d.w_full().flex().flex_col())
            .when(!self.full_width, |d| d.flex().items_center())
            .child(
                LongPress::new(slot_id(&self.id, "long_press"), div()
                    .id(slot_id(&self.id, "trigger"))
                    .min_w_0()
                    .max_w_full()
                    .when(self.full_width, |d| d.flex().flex_col().flex_1().w_full())
                    .on_mouse_down(MouseButton::Right, move |ev, win, app| {
                        app.stop_propagation();
                        open_right_click(true, ev.position, win, app);
                    })
                    .children(self.trigger))
                .on_long_press(move |pos, win, app| {
                    open_long_press(true, pos, win, app);
                }),
            )
            .child(
                PointPortal::new(slot_id(&self.id, "portal"), click_pos)
                    .open(is_open)
                    .priority(75)
                    .on_open_change_arc(Some(dismiss_portal))
                    .content(move |_win, _app| {
                        let total = entries.len();
                        let non_interactive: Vec<bool> = entries
                            .iter()
                            .map(|e| match e {
                                DropdownMenuEntry::Item(it) => it.disabled,
                                _ => true,
                            })
                            .collect();
                        let actions: Vec<Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>> =
                            entries
                                .iter()
                                .map(|e| match e {
                                    DropdownMenuEntry::Item(it) if !it.disabled => {
                                        it.on_click.clone()
                                    }
                                    _ => None,
                                })
                                .collect();

                        let active_k = active_state.clone();
                        let close_k = close_pick.clone();

                        div()
                            .min_w(px(188.0))
                            .max_w(px(288.0))
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .p_1()
                            .surface_popover(&theme)
                            .on_key_down(move |ev: &KeyDownEvent, win, app| {
                                if let Some(intent) =
                                    nav_key(&ev.keystroke.key, Orientation::Vertical)
                                {
                                    match intent {
                                        NavKey::Next
                                        | NavKey::Prev
                                        | NavKey::First
                                        | NavKey::Last => {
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
                                                if let Some(Some(cb)) = actions.get(cur) {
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
                                        let close_click = close_pick.clone();
                                        let is_active = active_idx == Some(idx);
                                        let fg = if item.destructive {
                                            theme.destructive
                                        } else {
                                            theme.popover_foreground
                                        };

                                        div()
                                            .id(child_id(&menu_id, "ctx_item", idx))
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
                                                d.bg(theme.accent)
                                                    .text_color(theme.accent_foreground)
                                            })
                                            .when(!item.disabled, |d| {
                                                d.hover(|s| {
                                                    s.bg(theme.accent)
                                                        .text_color(theme.accent_foreground)
                                                })
                                            })
                                            .when(item.disabled, |d| {
                                                d.opacity(0.5).cursor_not_allowed()
                                            })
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
                                                        div().flex_shrink_0().child(
                                                            Icon::new(icon).size(px(14.0)).color(fg),
                                                        )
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
                            }))
                    }),
            );

        refine_style(root, &style)
    }
}
