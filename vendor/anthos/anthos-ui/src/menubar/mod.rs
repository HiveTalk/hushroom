//! Menubar matching `shadcn/ui` v4 (`registry/new-york-v4/ui/menubar.tsx`).
//!
//! Coordinates active menu state across sibling [`MenubarMenu`]s so hovering across
//! triggers switches menus instantaneously once open, items close the menu upon
//! selection, and `Left`/`Right` arrow keys rove across menus.

mod items;
mod menu;

pub use items::{MenubarCheckboxItem, MenubarItem, MenubarRadioItem, MenubarSeparator};
pub use menu::MenubarMenu;

use std::sync::Arc;
use std::time::Duration;

use anthos_core::{refine_style, ActiveTheme, StyledExt};
use anthos_primitives::{slot_id, Controllable};
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, FocusHandle, IntoElement, KeyDownEvent,
    RenderOnce, StyleRefinement, Styled, Window,
};

struct MenubarHoverState {
    hovered_trigger: Option<usize>,
    hovered_surface: Option<usize>,
    generation: u64,
}

enum BarSlot {
    Menu(MenubarMenu),
    Custom(AnyElement),
}

#[derive(IntoElement)]
pub struct Menubar {
    id: ElementId,
    slots: Vec<BarSlot>,
    focus_handle: Option<FocusHandle>,
    style: StyleRefinement,
}

impl Menubar {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            slots: Vec::new(),
            focus_handle: None,
            style: StyleRefinement::default(),
        }
    }

    pub fn menu(mut self, menu: MenubarMenu) -> Self {
        self.slots.push(BarSlot::Menu(menu));
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.slots.push(BarSlot::Custom(child.into_any_element()));
        self
    }

    pub fn track_focus(mut self, handle: &FocusHandle) -> Self {
        self.focus_handle = Some(handle.clone());
        self
    }
}

impl RenderOnce for Menubar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();

        let active_ctrl = Controllable::new(
            slot_id(&self.id, "active_menu"),
            None,
            None::<usize>,
            window,
            cx,
        );
        let active_idx = active_ctrl.get();
        let active_setter = active_ctrl.setter();

        let focus = self.focus_handle.unwrap_or_else(|| {
            window
                .use_keyed_state(slot_id(&self.id, "focus"), cx, |_, cx| cx.focus_handle())
                .read(cx)
                .clone()
        });

        let hover_state =
            window.use_keyed_state(slot_id(&self.id, "hover_state"), cx, |_, _| {
                MenubarHoverState {
                    hovered_trigger: None,
                    hovered_surface: None,
                    generation: 0,
                }
            });

        let close_setter = active_setter.clone();
        let schedule_close_check = Arc::new(
            move |st: gpui::Entity<MenubarHoverState>, window: &mut Window, cx: &mut App| {
                let expected = st.update(cx, |s, _| {
                    s.generation = s.generation.wrapping_add(1);
                    s.generation
                });
                let set_none = close_setter.clone();
                window
                    .spawn(cx, async move |cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(180))
                            .await;
                        let _ = cx.update(|_win, app| {
                            let should_close = st.read(app).generation == expected
                                && st.read(app).hovered_trigger.is_none()
                                && st.read(app).hovered_surface.is_none();
                            if should_close {
                                set_none(None, app);
                            }
                        });
                    })
                    .detach();
            },
        );

        let menu_count = self
            .slots
            .iter()
            .filter(|s| matches!(s, BarSlot::Menu(_)))
            .count();

        let set_key = active_setter.clone();
        let mut menu_ordinal = 0usize;
        let children: Vec<AnyElement> = self
            .slots
            .into_iter()
            .map(|slot| match slot {
                BarSlot::Custom(el) => el,
                BarSlot::Menu(mut m) => {
                    let idx = menu_ordinal;
                    menu_ordinal += 1;
                    if m.is_open.is_none() {
                        let any_open = active_idx.is_some();
                        let is_this_open = active_idx == Some(idx);
                        let set_toggle = active_setter.clone();
                        let set_hover = active_setter.clone();
                        let user_toggle = m.on_toggle.take();
                        let f_menu = focus.clone();
                        let hs_trig = hover_state.clone();
                        let sched_trig = schedule_close_check.clone();

                        m.is_open = Some(is_this_open);
                        m.on_trigger_hover = Some(Arc::new(move |entered, win, app| {
                            if entered {
                                hs_trig.update(app, |s, _| {
                                    s.generation = s.generation.wrapping_add(1);
                                    s.hovered_trigger = Some(idx);
                                });
                                if any_open && !is_this_open {
                                    win.focus(&f_menu, app);
                                    set_hover(Some(idx), app);
                                }
                            } else {
                                hs_trig.update(app, |s, _| {
                                    if s.hovered_trigger == Some(idx) {
                                        s.hovered_trigger = None;
                                    }
                                });
                                if any_open {
                                    sched_trig(hs_trig.clone(), win, app);
                                }
                            }
                        }));

                        let hs_surf = hover_state.clone();
                        let sched_surf = schedule_close_check.clone();
                        m.on_surface_hover = Some(Arc::new(move |entered, win, app| {
                            if entered {
                                hs_surf.update(app, |s, _| {
                                    s.generation = s.generation.wrapping_add(1);
                                    s.hovered_surface = Some(idx);
                                });
                            } else {
                                hs_surf.update(app, |s, _| {
                                    if s.hovered_surface == Some(idx) {
                                        s.hovered_surface = None;
                                    }
                                });
                                sched_surf(hs_surf.clone(), win, app);
                            }
                        }));

                        let f_toggle = focus.clone();
                        let hs_toggle = hover_state.clone();
                        m.on_toggle = Some(Arc::new(move |open, win, app| {
                            hs_toggle.update(app, |s, _| {
                                s.generation = s.generation.wrapping_add(1);
                                if !open {
                                    s.hovered_surface = None;
                                }
                            });
                            if open {
                                win.focus(&f_toggle, app);
                                set_toggle(Some(idx), app);
                            } else if is_this_open {
                                set_toggle(None, app);
                            }
                            if let Some(ref cb) = user_toggle {
                                cb(open, win, app);
                            }
                        }));
                    }
                    m.into_any_element()
                }
            })
            .collect();

        let root = div()
            .id(self.id)
            .flex()
            .flex_wrap()
            .max_w_full()
            .items_center()
            .min_h(px(36.0))
            .px_1()
            .py_0p5()
            .gap_1()
            .rounded(theme.radius_md())
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .elevation_xs()
            .track_focus(&focus)
            .on_key_down(move |ev: &KeyDownEvent, _win, app| {
                if menu_count == 0 {
                    return;
                }
                match ev.keystroke.key.as_str() {
                    "right" if active_idx.is_some() => {
                        app.stop_propagation();
                        let cur = active_idx.unwrap_or(0);
                        set_key(Some((cur + 1) % menu_count), app);
                    }
                    "left" if active_idx.is_some() => {
                        app.stop_propagation();
                        let cur = active_idx.unwrap_or(0);
                        set_key(Some((cur + menu_count - 1) % menu_count), app);
                    }
                    "escape" if active_idx.is_some() => {
                        app.stop_propagation();
                        set_key(None, app);
                    }
                    _ => {}
                }
            })
            .children(children);

        refine_style(root, &self.style)
    }
}

impl Styled for Menubar {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}
