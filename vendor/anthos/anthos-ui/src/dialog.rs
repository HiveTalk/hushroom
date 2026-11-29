//! Modal Dialog matching `shadcn/ui` v4 (`registry/new-york-v4/ui/dialog.tsx`),
//! composed cleanly over [`ModalShell`].

use std::sync::Arc;

use anthos_core::Space;
use anthos_primitives::{slot_id, Controllable, ModalLayout};
use gpui::{
    div, prelude::*, px, AnyElement, App, ClickEvent, ElementId, IntoElement, RenderOnce,
    SharedString, StyleRefinement, Styled, Window,
};

use crate::button::{Button, ButtonVariant};
use crate::modal_shell::ModalShell;

#[derive(IntoElement)]
pub struct Dialog {
    id: ElementId,
    style: StyleRefinement,
    title: SharedString,
    description: Option<SharedString>,
    content: Option<AnyElement>,
    confirm_label: SharedString,
    cancel_label: SharedString,
    is_destructive: bool,
    show_close_button: bool,
    open: Option<bool>,
    default_open: bool,
    on_confirm: Option<Arc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
    on_cancel: Option<Arc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
    on_open_change: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
}

impl Dialog {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            title: title.into(),
            description: None,
            content: None,
            confirm_label: "Continue".into(),
            cancel_label: "Cancel".into(),
            is_destructive: false,
            show_close_button: true,
            open: None,
            default_open: true,
            on_confirm: None,
            on_cancel: None,
            on_open_change: None,
        }
    }

    pub fn description(mut self, desc: impl Into<SharedString>) -> Self {
        self.description = Some(desc.into());
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.content = Some(child.into_any_element());
        self
    }

    pub fn confirm_label(mut self, label: impl Into<SharedString>) -> Self {
        self.confirm_label = label.into();
        self
    }

    pub fn cancel_label(mut self, label: impl Into<SharedString>) -> Self {
        self.cancel_label = label.into();
        self
    }

    pub fn destructive(mut self, destructive: bool) -> Self {
        self.is_destructive = destructive;
        self
    }

    pub fn show_close_button(mut self, show: bool) -> Self {
        self.show_close_button = show;
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    pub fn default_open(mut self, default_open: bool) -> Self {
        self.default_open = default_open;
        self
    }

    pub fn on_confirm(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_confirm = Some(Arc::new(handler));
        self
    }

    pub fn on_cancel(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_cancel = Some(Arc::new(handler));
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

impl Styled for Dialog {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Dialog {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = Controllable::new(
            slot_id(&self.id, "open"),
            self.open,
            self.default_open,
            window,
            cx,
        );
        let is_open = state.get();
        let setter = state.setter();

        let on_cancel_ext = self.on_cancel;
        let on_open_ext = self.on_open_change;
        let emit_open: Arc<dyn Fn(bool, &mut Window, &mut App) + 'static> = Arc::new(
            move |next: bool, win: &mut Window, app: &mut App| {
                setter(next, app);
                if !next {
                    if let Some(ref cancel) = on_cancel_ext {
                        cancel(&ClickEvent::default(), win, app);
                    }
                }
                if let Some(ref cb) = on_open_ext {
                    cb(next, win, app);
                }
            },
        );

        let close_cancel = emit_open.clone();
        let cancel_btn = Button::new(slot_id(&self.id, "cancel"), self.cancel_label)
            .variant(ButtonVariant::Outline)
            .on_click(move |_ev, w, app| close_cancel(false, w, app));

        let close_confirm = emit_open.clone();
        let on_confirm = self.on_confirm;
        let confirm_btn = Button::new(slot_id(&self.id, "confirm"), self.confirm_label)
            .variant(if self.is_destructive {
                ButtonVariant::Destructive
            } else {
                ButtonVariant::Default
            })
            .on_click(move |ev, w, app| {
                if let Some(ref cb) = on_confirm {
                    cb(ev, w, app);
                } else {
                    close_confirm(false, w, app);
                }
            });

        let mut shell = ModalShell::new(self.id)
            .open(is_open)
            .layout(ModalLayout::Centered)
            .priority(90)
            .width(px(480.0))
            .title(self.title)
            .show_close_button(self.show_close_button)
            .on_open_change_arc(Some(emit_open))
            .footer(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(anthos_core::ActiveTheme::theme(cx).space(Space::Sm))
                    .child(cancel_btn)
                    .child(confirm_btn),
            );

        if let Some(desc) = self.description {
            shell = shell.description(desc);
        }
        if let Some(body) = self.content {
            shell = shell.child(body);
        }
        *shell.style() = self.style;
        shell
    }
}
