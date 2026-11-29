//! Hierarchical tree explorer with `16px` indentation guide rails & optional `uniform_list` virtualization.

mod model;
mod row;

pub use model::{flatten_tree, FlatTreeItem, TreeNode};

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use anthos_core::{refine_style, ActiveTheme, ControlSize, Sizable};
use anthos_primitives::{slot_id, Controllable};
use gpui::{
    div, prelude::*, uniform_list, AnyElement, App, ElementId, IntoElement, Pixels, RenderOnce,
    SharedString, StyleRefinement, Styled, UniformListScrollHandle, Window,
};

use row::render_tree_row;

#[derive(IntoElement)]
pub struct Tree {
    id: ElementId,
    roots: Vec<TreeNode>,
    expanded: Option<HashSet<SharedString>>,
    default_expanded: HashSet<SharedString>,
    selected: Option<Option<SharedString>>,
    default_selected: Option<SharedString>,
    height: Option<Pixels>,
    size: ControlSize,
    scroll_handle: Option<UniformListScrollHandle>,
    bordered: bool,
    empty_message: Option<SharedString>,
    style: StyleRefinement,
    on_toggle_expand: Option<Arc<dyn Fn(SharedString, &mut Window, &mut App) + 'static>>,
    on_select: Option<Arc<dyn Fn(SharedString, &mut Window, &mut App) + 'static>>,
}

impl Tree {
    pub fn new(id: impl Into<ElementId>, roots: Vec<TreeNode>) -> Self {
        Self {
            id: id.into(),
            roots,
            expanded: None,
            default_expanded: HashSet::new(),
            selected: None,
            default_selected: None,
            height: None,
            size: ControlSize::default(),
            scroll_handle: None,
            bordered: true,
            empty_message: None,
            style: StyleRefinement::default(),
            on_toggle_expand: None,
            on_select: None,
        }
    }

    pub fn expanded(mut self, expanded: HashSet<SharedString>) -> Self {
        self.expanded = Some(expanded);
        self
    }

    pub fn default_expanded(
        mut self,
        ids: impl IntoIterator<Item = impl Into<SharedString>>,
    ) -> Self {
        self.default_expanded = ids.into_iter().map(|s| s.into()).collect();
        self
    }

    pub fn selected(mut self, selected: Option<SharedString>) -> Self {
        self.selected = Some(selected);
        self
    }

    pub fn default_selected(mut self, selected: impl Into<SharedString>) -> Self {
        self.default_selected = Some(selected.into());
        self
    }

    pub fn height(mut self, height: Pixels) -> Self {
        self.height = Some(height);
        self
    }

    pub fn track_scroll(mut self, handle: &UniformListScrollHandle) -> Self {
        self.scroll_handle = Some(handle.clone());
        self
    }

    pub fn bordered(mut self, bordered: bool) -> Self {
        self.bordered = bordered;
        self
    }

    pub fn empty_message(mut self, message: impl Into<SharedString>) -> Self {
        self.empty_message = Some(message.into());
        self
    }

    pub fn on_toggle_expand(
        mut self,
        handler: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle_expand = Some(Arc::new(handler));
        self
    }

    pub fn on_select(
        mut self,
        handler: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Arc::new(handler));
        self
    }
}

impl Sizable for Tree {
    fn with_control_size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }
}

impl Styled for Tree {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Tree {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let pad_px = match self.size {
            ControlSize::Xs => gpui::px(2.0),
            ControlSize::Sm => gpui::px(3.0),
            ControlSize::Md => gpui::px(4.0),
            ControlSize::Lg => gpui::px(6.0),
        };
        let exp_ctrl = Controllable::new(
            slot_id(&self.id, "expanded"),
            self.expanded,
            self.default_expanded,
            window,
            cx,
        );
        let sel_ctrl = Controllable::new(
            slot_id(&self.id, "selected"),
            self.selected,
            self.default_selected,
            window,
            cx,
        );
        let expanded_set = exp_ctrl.get();
        let selected_id = sel_ctrl.get();
        let exp_setter = exp_ctrl.setter();
        let sel_setter = sel_ctrl.setter();

        let flat = Rc::new(flatten_tree(&self.roots, &expanded_set));
        let exp_snap = expanded_set;
        let user_toggle = self.on_toggle_expand;
        let toggle_fn: Arc<dyn Fn(SharedString, &mut Window, &mut App)> =
            Arc::new(move |id, win, app| {
                let mut next = exp_snap.clone();
                if !next.remove(&id) {
                    next.insert(id.clone());
                }
                exp_setter(next, app);
                if let Some(ref cb) = user_toggle {
                    cb(id, win, app);
                }
            });

        let user_select = self.on_select;
        let select_fn: Arc<dyn Fn(SharedString, &mut Window, &mut App)> =
            Arc::new(move |id, win, app| {
                sel_setter(Some(id.clone()), app);
                if let Some(ref cb) = user_select {
                    cb(id, win, app);
                }
            });

        let body: AnyElement = if flat.is_empty() {
            let msg = self
                .empty_message
                .unwrap_or_else(|| SharedString::new_static("No matching files."));
            div()
                .w_full()
                .py_6()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(msg)
                .into_any_element()
        } else if let Some(h) = self.height {
            let tree_id = self.id.clone();
            let flat_rc = flat.clone();
            let sel_rc = selected_id.clone();
            let theme_rc = theme.clone();
            let mut list = uniform_list(
                slot_id(&self.id, "viewport"),
                flat.len(),
                move |range, _win, _app| {
                    range
                        .map(|ix| {
                            let item = &flat_rc[ix];
                            let is_sel = selected_id_match(&sel_rc, &item.id);
                            render_tree_row(
                                &tree_id,
                                ix,
                                item,
                                is_sel,
                                &theme_rc,
                                toggle_fn.clone(),
                                select_fn.clone(),
                            )
                        })
                        .collect::<Vec<AnyElement>>()
                },
            )
            .size_full();
            if let Some(ref handle) = self.scroll_handle {
                list = list.track_scroll(handle);
            }
            div()
                .w_full()
                .h(h)
                .overflow_hidden()
                .p(pad_px)
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(list)
                .into_any_element()
        } else {
            let tree_id = self.id.clone();
            div()
                .w_full()
                .min_w_0()
                .p(pad_px)
                .flex()
                .flex_col()
                .children((0..flat.len()).map(|ix| {
                    let item = &flat[ix];
                    let is_sel = selected_id.as_ref() == Some(&item.id);
                    render_tree_row(
                        &tree_id,
                        ix,
                        item,
                        is_sel,
                        &theme,
                        toggle_fn.clone(),
                        select_fn.clone(),
                    )
                }))
                .into_any_element()
        };

        let root = div()
            .id(self.id)
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .when(self.bordered, |d| {
                d.bg(theme.card)
                    .border_1()
                    .border_color(theme.border)
                    .rounded(theme.radius_lg())
            })
            .child(body);

        refine_style(root, &self.style)
    }
}

fn selected_id_match(sel: &Option<SharedString>, id: &SharedString) -> bool {
    sel.as_ref() == Some(id)
}
