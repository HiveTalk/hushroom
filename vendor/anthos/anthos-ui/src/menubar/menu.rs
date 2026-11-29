use std::sync::Arc;

use anthos_core::{refine_style, ActiveTheme, StyledExt};
use anthos_primitives::{slot_id, Align, Controllable, Popper, Side};
use gpui::{
    div, prelude::*, px, AnyElement, App, ElementId, IntoElement, MouseButton, RenderOnce,
    SharedString, StyleRefinement, Styled, Window,
};

use super::items::{MenubarCheckboxItem, MenubarItem, MenubarRadioItem, MenubarSeparator};

enum MenuEntry {
    Action(MenubarItem),
    Checkbox(MenubarCheckboxItem),
    Radio(MenubarRadioItem),
    Separator,
    Custom(AnyElement),
}

#[derive(IntoElement)]
pub struct MenubarMenu {
    id: ElementId,
    label: SharedString,
    pub(super) is_open: Option<bool>,
    entries: Vec<MenuEntry>,
    style: StyleRefinement,
    pub(super) on_trigger_hover: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
    pub(super) on_surface_hover: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
    pub(super) on_toggle: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
}

impl MenubarMenu {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            is_open: None,
            entries: Vec::new(),
            style: StyleRefinement::default(),
            on_trigger_hover: None,
            on_surface_hover: None,
            on_toggle: None,
        }
    }

    pub fn open(mut self, is_open: bool) -> Self {
        self.is_open = Some(is_open);
        self
    }

    pub fn action(mut self, item: MenubarItem) -> Self {
        self.entries.push(MenuEntry::Action(item));
        self
    }

    pub fn checkbox(mut self, item: MenubarCheckboxItem) -> Self {
        self.entries.push(MenuEntry::Checkbox(item));
        self
    }

    pub fn radio(mut self, item: MenubarRadioItem) -> Self {
        self.entries.push(MenuEntry::Radio(item));
        self
    }

    pub fn separator(mut self) -> Self {
        self.entries.push(MenuEntry::Separator);
        self
    }

    pub fn item(mut self, item: impl IntoElement) -> Self {
        self.entries.push(MenuEntry::Custom(item.into_any_element()));
        self
    }

    pub fn on_toggle(
        mut self,
        handler: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle = Some(Arc::new(handler));
        self
    }
}

impl Styled for MenubarMenu {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for MenubarMenu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let open_ctrl = Controllable::new(
            slot_id(&self.id, "open"),
            self.is_open,
            false,
            window,
            cx,
        );
        let is_open = open_ctrl.get();
        let emit_open = open_ctrl.emitter(self.on_toggle);
        let next_open = !is_open;
        let emit_trigger = emit_open.clone();
        let trig_hover = self.on_trigger_hover;
        let surf_hover = self.on_surface_hover;
        let surf_id = slot_id(&self.id, "surface");

        let trigger = refine_style(
            div()
                .id(slot_id(&self.id, "trigger"))
                .flex()
                .flex_shrink_0()
                .whitespace_nowrap()
                .items_center()
                .px_2p5()
                .py_1()
                .rounded(theme.radius_sm())
                .text_sm()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(if is_open {
                    theme.accent_foreground
                } else {
                    theme.foreground
                })
                .bg(if is_open {
                    theme.accent
                } else {
                    gpui::transparent_black()
                })
                .hover(|s| s.bg(theme.accent).text_color(theme.accent_foreground))
                .when_some(trig_hover, |d, cb| {
                    d.on_hover(move |entered, win, app| cb(*entered, win, app))
                })
                .on_mouse_down(MouseButton::Left, move |_ev, window, cx| {
                    cx.stop_propagation();
                    emit_trigger(next_open, window, cx);
                })
                .child(self.label),
            &self.style,
        );

        let has_entries = !self.entries.is_empty();
        let close_for_items = emit_open.clone();
        let rendered_entries: Vec<AnyElement> = self
            .entries
            .into_iter()
            .map(|entry| match entry {
                MenuEntry::Action(mut it) => {
                    let close = close_for_items.clone();
                    it.close_menu = Some(Arc::new(move |win, app| close(false, win, app)));
                    it.into_any_element()
                }
                MenuEntry::Checkbox(mut cb) => {
                    let close = close_for_items.clone();
                    cb.close_menu = Some(Arc::new(move |win, app| close(false, win, app)));
                    cb.into_any_element()
                }
                MenuEntry::Radio(mut rd) => {
                    let close = close_for_items.clone();
                    rd.close_menu = Some(Arc::new(move |win, app| close(false, win, app)));
                    rd.into_any_element()
                }
                MenuEntry::Separator => MenubarSeparator::new().into_any_element(),
                MenuEntry::Custom(el) => el,
            })
            .collect();

        Popper::new(self.id)
            .open(is_open && has_entries)
            .side(Side::Bottom)
            .align(Align::Start)
            .side_offset(px(6.0))
            .priority(70)
            .on_open_change_arc(Some(emit_open))
            .trigger(trigger)
            .content(move |_win, _app| {
                div()
                    .id(surf_id)
                    .w(px(220.0))
                    .flex()
                    .flex_col()
                    .p_1()
                    .surface_popover(&theme)
                    .when_some(surf_hover, |d, cb| {
                        d.on_hover(move |entered, win, app| cb(*entered, win, app))
                    })
                    .children(rendered_entries)
            })
    }
}
