//! Command palette dialog matching `shadcn/ui` v4 (`registry/new-york-v4/ui/command.tsx`).

use std::sync::Arc;

use anthos_core::{refine_style, ActiveTheme, StyledExt as _};
use anthos_icons::{Icon, Lucide};
use anthos_primitives::{child_id, slot_id, Controllable, ModalLayout, ModalPortal};
use anthos_text::Input;
use gpui::{
    div, prelude::*, px, App, ElementId, IntoElement, RenderOnce, SharedString, StyleRefinement,
    Styled, Window,
};

use crate::kbd::Kbd;

pub struct CommandAction {
    pub icon: Option<Lucide>,
    pub label: SharedString,
    pub shortcut: Option<SharedString>,
}

#[derive(IntoElement)]
pub struct CommandDialog {
    id: ElementId,
    style: StyleRefinement,
    open: Option<bool>,
    actions: Vec<CommandAction>,
    on_close: Option<Arc<dyn Fn(&mut Window, &mut App) + 'static>>,
    on_open_change: Option<Arc<dyn Fn(bool, &mut Window, &mut App) + 'static>>,
    on_select: Option<Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
}

impl CommandDialog {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            open: None,
            actions: Vec::new(),
            on_close: None,
            on_open_change: None,
            on_select: None,
        }
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    pub fn action(
        mut self,
        icon: Lucide,
        label: impl Into<SharedString>,
        shortcut: Option<&str>,
    ) -> Self {
        self.actions.push(CommandAction {
            icon: Some(icon),
            label: label.into(),
            shortcut: shortcut.map(|s| s.into()),
        });
        self
    }

    pub fn action_simple(
        mut self,
        label: impl Into<SharedString>,
        shortcut: Option<&str>,
    ) -> Self {
        self.actions.push(CommandAction {
            icon: None,
            label: label.into(),
            shortcut: shortcut.map(|s| s.into()),
        });
        self
    }

    pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Arc::new(handler));
        self
    }

    pub fn on_open_change(
        mut self,
        handler: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Arc::new(handler));
        self
    }

    pub fn on_select(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Arc::new(handler));
        self
    }
}

impl Styled for CommandDialog {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for CommandDialog {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let state = Controllable::new(
            slot_id(&self.id, "open"),
            self.open,
            false,
            window,
            cx,
        );
        let is_open = state.get();
        let setter = state.setter();

        let on_close = self.on_close;
        let on_open_ext = self.on_open_change;
        let emit_open: Arc<dyn Fn(bool, &mut Window, &mut App) + 'static> = Arc::new(
            move |next: bool, win: &mut Window, app: &mut App| {
                setter(next, app);
                if !next {
                    if let Some(ref close) = on_close {
                        close(win, app);
                    }
                }
                if let Some(ref cb) = on_open_ext {
                    cb(next, win, app);
                }
            },
        );

        let search_state = window.use_keyed_state(
            slot_id(&self.id, "search_query"),
            cx,
            |_, _| String::new(),
        );
        let query = search_state.read(cx).clone();

        let cmd_id = self.id.clone();
        let style = self.style;
        let actions = self.actions;
        let on_select = self.on_select;
        let close_fn = emit_open.clone();

        ModalPortal::new(self.id)
            .open(is_open)
            .layout(ModalLayout::Centered)
            .priority(100)
            .on_open_change_arc(Some(emit_open))
            .content(move |_win, _app| {
                let q_lower = query.trim().to_lowercase();
                let filtered: Vec<(usize, CommandAction)> = actions
                    .into_iter()
                    .enumerate()
                    .filter(|(_, act)| {
                        q_lower.is_empty() || act.label.to_lowercase().contains(&q_lower)
                    })
                    .collect();

                let s_state = search_state.clone();
                let close_btn_fn = close_fn.clone();

                let panel = div()
                    .flex()
                    .flex_col()
                    .w(px(520.0))
                    .max_w_full()
                    .rounded(theme.radius_lg())
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.popover)
                    .text_color(theme.popover_foreground)
                    .elevation_lg()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .px_4()
                            .py_2()
                            .border_b_1()
                            .border_color(theme.border)
                            .child(
                                Icon::new(Lucide::Search)
                                    .size(px(16.0))
                                    .color(theme.muted_foreground),
                            )
                            .child(
                                div().flex_1().child(
                                    Input::new(slot_id(&cmd_id, "search_input"))
                                        .value(query)
                                        .chromeless(true)
                                        .placeholder("Type a command or search...")
                                        .on_change(move |new_val, _w, cx| {
                                            s_state.update(cx, |q, cx| {
                                                *q = new_val;
                                                cx.notify();
                                            });
                                        }),
                                ),
                            )
                            .child(
                                div()
                                    .id(slot_id(&cmd_id, "esc_btn"))
                                    .px_2()
                                    .py_0p5()
                                    .rounded(theme.radius_xs())
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .hover(|s| s.text_color(theme.foreground))
                                    .on_click(move |_ev, w, app| close_btn_fn(false, w, app))
                                    .child(Kbd::new("ESC")),
                            ),
                    )
                    .child(
                        div()
                            .id(slot_id(&cmd_id, "results"))
                            .flex()
                            .flex_col()
                            .max_h(px(320.0))
                            .overflow_y_scroll()
                            .on_scroll(|_, _, cx| cx.stop_propagation())
                            .p_1p5()
                            .gap_0p5()
                            .when(filtered.is_empty(), |this| {
                                this.child(
                                    div()
                                        .py_8()
                                        .text_center()
                                        .text_sm()
                                        .text_color(theme.muted_foreground)
                                        .child("No results found."),
                                )
                            })
                            .children(filtered.into_iter().map(|(orig_idx, act)| {
                                let select_fn = on_select.clone();
                                let close_pick = close_fn.clone();
                                let shortcut = act.shortcut;

                                div()
                                    .id(child_id(&cmd_id, "cmd_item", orig_idx))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px_3()
                                    .py_2()
                                    .rounded(theme.radius_sm())
                                    .hover(|s| {
                                        s.bg(theme.accent).text_color(theme.accent_foreground)
                                    })
                                    .on_click(move |_ev, window, app| {
                                        if let Some(ref cb) = select_fn {
                                            cb(orig_idx, window, app);
                                        }
                                        close_pick(false, window, app);
                                    })
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_3()
                                            .children(act.icon.map(|icon| {
                                                Icon::new(icon)
                                                    .size(px(16.0))
                                                    .color(theme.muted_foreground)
                                            }))
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(theme.popover_foreground)
                                                    .child(act.label),
                                            ),
                                    )
                                    .children(shortcut.map(Kbd::new))
                            })),
                    );
                refine_style(panel, &style)
            })
    }
}
