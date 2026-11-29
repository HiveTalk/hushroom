//! NavigationMenu matching `shadcn/ui` v4 (`registry/new-york-v4/ui/navigation-menu.tsx`).
//!
//! Coordinates hover-intent + click panel switching across sibling
//! [`NavigationMenuTrigger`]s with a close-grace hover bridge into floating content.

mod items;

pub use items::{NavigationMenuContentItem, NavigationMenuLink, NavigationMenuTrigger};

use std::sync::Arc;
use std::time::Duration;

use anthos_core::refine_style;
use anthos_primitives::slot_id;
use gpui::{
    div, prelude::*, AnyElement, App, ElementId, IntoElement, RenderOnce, StyleRefinement,
    Styled, Window,
};

struct NavHoverState {
    active_idx: Option<usize>,
    hovered_trigger: Option<usize>,
    hovered_surface: Option<usize>,
    generation: u64,
}

enum NavSlot {
    Trigger(NavigationMenuTrigger),
    Custom(AnyElement),
}

#[derive(IntoElement)]
pub struct NavigationMenu {
    id: ElementId,
    slots: Vec<NavSlot>,
    style: StyleRefinement,
}

impl NavigationMenu {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            slots: Vec::new(),
            style: StyleRefinement::default(),
        }
    }

    pub fn item(mut self, trigger: NavigationMenuTrigger) -> Self {
        self.slots.push(NavSlot::Trigger(trigger));
        self
    }

    pub fn link(mut self, link: NavigationMenuLink) -> Self {
        self.slots.push(NavSlot::Custom(link.into_any_element()));
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.slots.push(NavSlot::Custom(child.into_any_element()));
        self
    }
}

impl RenderOnce for NavigationMenu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(slot_id(&self.id, "nav_state"), cx, |_, _| {
            NavHoverState {
                active_idx: None,
                hovered_trigger: None,
                hovered_surface: None,
                generation: 0,
            }
        });
        let active_idx = state.read(cx).active_idx;

        let schedule_close_check =
            move |st: gpui::Entity<NavHoverState>, window: &mut Window, cx: &mut App| {
                let expected = st.update(cx, |s, _| {
                    s.generation = s.generation.wrapping_add(1);
                    s.generation
                });
                window
                    .spawn(cx, async move |cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(160))
                            .await;
                        let _ = cx.update(|_win, app| {
                            st.update(app, |s, app| {
                                if s.generation == expected
                                    && s.hovered_trigger.is_none()
                                    && s.hovered_surface.is_none()
                                    && s.active_idx.is_some()
                                {
                                    s.active_idx = None;
                                    app.notify();
                                }
                            });
                        });
                    })
                    .detach();
            };

        let mut trig_ordinal = 0usize;
        let children: Vec<AnyElement> = self
            .slots
            .into_iter()
            .map(|slot| match slot {
                NavSlot::Custom(el) => el,
                NavSlot::Trigger(mut trig) => {
                    let idx = trig_ordinal;
                    trig_ordinal += 1;
                    if trig.is_open.is_none() {
                        let is_this_open = active_idx == Some(idx);
                        trig.is_open = Some(is_this_open);

                        let st_hover = state.clone();
                        trig.on_trigger_hover = Some(Arc::new(move |entered, win, app| {
                            if entered {
                                st_hover.update(app, |s, app| {
                                    s.generation = s.generation.wrapping_add(1);
                                    s.hovered_trigger = Some(idx);
                                    if s.active_idx != Some(idx) {
                                        s.active_idx = Some(idx);
                                        app.notify();
                                    }
                                });
                            } else {
                                st_hover.update(app, |s, _| {
                                    if s.hovered_trigger == Some(idx) {
                                        s.hovered_trigger = None;
                                    }
                                });
                                schedule_close_check(st_hover.clone(), win, app);
                            }
                        }));

                        let st_surf = state.clone();
                        trig.on_surface_hover = Some(Arc::new(move |entered, win, app| {
                            if entered {
                                st_surf.update(app, |s, _| {
                                    s.generation = s.generation.wrapping_add(1);
                                    s.hovered_surface = Some(idx);
                                });
                            } else {
                                st_surf.update(app, |s, _| {
                                    if s.hovered_surface == Some(idx) {
                                        s.hovered_surface = None;
                                    }
                                });
                                schedule_close_check(st_surf.clone(), win, app);
                            }
                        }));

                        let st_toggle = state.clone();
                        let user_toggle = trig.on_toggle.take();
                        trig.on_toggle = Some(Arc::new(move |open, win, app| {
                            st_toggle.update(app, |s, app| {
                                s.generation = s.generation.wrapping_add(1);
                                if open {
                                    s.active_idx = Some(idx);
                                } else if s.active_idx == Some(idx) {
                                    s.active_idx = None;
                                    s.hovered_trigger = None;
                                    s.hovered_surface = None;
                                }
                                app.notify();
                            });
                            if let Some(ref cb) = user_toggle {
                                cb(open, win, app);
                            }
                        }));
                    }
                    trig.into_any_element()
                }
            })
            .collect();

        let root = div()
            .id(self.id)
            .relative()
            .flex()
            .items_center()
            .gap_1()
            .children(children);

        refine_style(root, &self.style)
    }
}

impl Styled for NavigationMenu {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}
