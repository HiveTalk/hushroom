//! Accordion matching `shadcn/ui` v4 (`registry/new-york-v4/ui/accordion.tsx`).
//!
//! Uses [`anthos_primitives::Collapse`] for smooth measured height + opacity transitions,
//! [`anthos_primitives::Controllable`] for controlled and uncontrolled expansion, and
//! [`anthos_primitives::roving`] for vertical keyboard navigation.

use std::sync::Arc;

use anthos_core::{motion, refine_style, ActiveTheme, Disableable, StyledExt};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::roving::{move_index, nav_key, NavKey, Orientation};
use anthos_primitives::{slot_id, Collapse, Controllable};
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, FocusHandle, IntoElement, KeyDownEvent,
    RenderOnce, SharedString, StyleRefinement, Styled, Window,
};

#[derive(IntoElement)]
pub struct AccordionItem {
    id: ElementId,
    title: SharedString,
    content: Option<AnyElement>,
    is_open: Option<bool>,
    disabled: bool,
    style: StyleRefinement,
    on_toggle: Option<Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static>>,
}

impl AccordionItem {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            content: None,
            is_open: None,
            disabled: false,
            style: StyleRefinement::default(),
            on_toggle: None,
        }
    }

    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.is_open = Some(open);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_toggle(
        mut self,
        handler: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle = Some(Box::new(handler));
        self
    }
}

impl Disableable for AccordionItem {
    fn with_disabled(self, disabled: bool) -> Self {
        AccordionItem::disabled(self, disabled)
    }
}

impl Styled for AccordionItem {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for AccordionItem {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let open_ctrl = Controllable::new(
            slot_id(&self.id, "item_open"),
            self.is_open,
            false,
            window,
            cx,
        );
        let is_open = open_ctrl.get();
        let setter = open_ctrl.setter();

        let trigger_id = slot_id(&self.id, "trigger");
        let panel_id = slot_id(&self.id, "panel");

        let icon = if is_open {
            Lucide::ChevronUp
        } else {
            Lucide::ChevronDown
        };

        let on_toggle = self.on_toggle;
        let content_node = self.content.map(|c| {
            div()
                .pt_0p5()
                .pb_4()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(c)
                .into_any_element()
        });

        let root = div()
            .id(self.id)
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .id(trigger_id)
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .py_4()
                    .when(!self.disabled, |d| {
                        d
                            .hover(|s| s.text_color(theme.foreground).underline())
                            .on_click(move |ev, window, app| {
                                setter(!is_open, app);
                                if let Some(ref toggle) = on_toggle {
                                    toggle(ev, window, app);
                                }
                            })
                    })
                    .when(self.disabled, |d| d.disabled_style(true).cursor_not_allowed())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(self.title),
                    )
                    .child(
                        div().flex_shrink_0().child(
                            Icon::new(icon)
                                .size(px(16.0))
                                .color(theme.muted_foreground),
                        ),
                    ),
            )
            .child(
                Collapse::new(panel_id, is_open)
                    .spec(motion::collapse())
                    .child_opt(content_node),
            );

        refine_style(root, &self.style)
    }
}

/// Container for [`AccordionItem`]s with single-item uncontrolled/controlled state and keyboard navigation.
#[derive(IntoElement)]
pub struct Accordion {
    id: ElementId,
    items: Vec<AccordionItem>,
    default_open: Option<usize>,
    focus_handle: Option<FocusHandle>,
    style: StyleRefinement,
    on_toggle_index: Option<Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
}

impl Accordion {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            items: Vec::new(),
            default_open: None,
            focus_handle: None,
            style: StyleRefinement::default(),
            on_toggle_index: None,
        }
    }

    pub fn default_open(mut self, index: Option<usize>) -> Self {
        self.default_open = index;
        self
    }

    pub fn item(mut self, item: AccordionItem) -> Self {
        self.items.push(item);
        self
    }

    pub fn track_focus(mut self, handle: &FocusHandle) -> Self {
        self.focus_handle = Some(handle.clone());
        self
    }

    pub fn on_toggle_index(
        mut self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle_index = Some(Arc::new(handler));
        self
    }
}

impl Styled for Accordion {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Accordion {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let any_explicit = self.items.iter().any(|it| it.is_open.is_some());
        let explicit_idx = if any_explicit {
            Some(self.items.iter().position(|it| it.is_open == Some(true)))
        } else {
            None
        };

        let open_ctrl = Controllable::new(
            slot_id(&self.id, "open_idx"),
            explicit_idx,
            self.default_open,
            window,
            cx,
        );
        let active_idx = open_ctrl.get();
        let setter = open_ctrl.setter();

        let on_toggle = self.on_toggle_index.clone();
        let num_items = self.items.len();
        let item_disabled: Vec<bool> = self.items.iter().map(|it| it.disabled).collect();

        let focus = self.focus_handle.unwrap_or_else(|| {
            window
                .use_keyed_state(slot_id(&self.id, "focus"), cx, |_, cx| cx.focus_handle())
                .read(cx)
                .clone()
        });

        let setter_k = setter.clone();
        let on_toggle_k = on_toggle.clone();

        let acc = div()
            .id(self.id)
            .flex()
            .flex_col()
            .w_full()
            .track_focus(&focus)
            .on_key_down(move |ev: &KeyDownEvent, win, app| {
                if let Some(intent) = nav_key(&ev.keystroke.key, Orientation::Vertical) {
                    match intent {
                        NavKey::Next | NavKey::Prev | NavKey::First | NavKey::Last => {
                            if let Some(new_idx) = move_index(
                                active_idx,
                                num_items,
                                intent,
                                true,
                                |i| item_disabled.get(i).copied().unwrap_or(false),
                            ) {
                                app.stop_propagation();
                                setter_k(Some(new_idx), app);
                                if let Some(ref cb) = on_toggle_k {
                                    cb(new_idx, win, app);
                                }
                            }
                        }
                        NavKey::Activate => {
                            if let Some(idx) = active_idx {
                                app.stop_propagation();
                                setter_k(None, app);
                                if let Some(ref cb) = on_toggle_k {
                                    cb(idx, win, app);
                                }
                            }
                        }
                    }
                }
            });

        let rendered_items: Vec<_> = self
            .items
            .into_iter()
            .enumerate()
            .map(|(idx, mut item)| {
                let item_is_open = item.is_open.unwrap_or(active_idx == Some(idx));
                item.is_open = Some(item_is_open);
                if item.on_toggle.is_none() {
                    let cb = on_toggle.clone();
                    let set_click = setter.clone();
                    item = item.on_toggle(move |_ev, win, app| {
                        let next = if active_idx == Some(idx) {
                            None
                        } else {
                            Some(idx)
                        };
                        set_click(next, app);
                        if let Some(ref cb) = cb {
                            cb(idx, win, app);
                        }
                    });
                }
                item
            })
            .collect();

        refine_style(acc.children(rendered_items), &self.style)
    }
}
