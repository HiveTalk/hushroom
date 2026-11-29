//! Named workspace pane focus scopes (`FocusScope`) and `F6` / `Shift+F6` cycling.

use gpui::{
    div, AnyElement, App, ElementId, FocusHandle, Global, InteractiveElement,
    IntoElement, KeyBinding, MouseButton, ParentElement, RenderOnce, SharedString, StyleRefinement,
    Styled, Window,
};

gpui::actions!(anthos_primitives, [FocusNextPane, FocusPrevPane]);

struct FocusBindingsInitialized;
impl Global for FocusBindingsInitialized {}

/// Idempotently binds `F6` ([`FocusNextPane`]) and `Shift+F6` ([`FocusPrevPane`]) globally.
pub fn ensure_focus_keybindings(cx: &mut App) {
    if cx.has_global::<FocusBindingsInitialized>() {
        return;
    }
    cx.set_global(FocusBindingsInitialized);
    cx.bind_keys([
        KeyBinding::new("f6", FocusNextPane, None),
        KeyBinding::new("shift-f6", FocusPrevPane, None),
    ]);
}

/// Metadata and live [`FocusHandle`] for a registered workspace pane.
#[derive(Clone, Debug)]
pub struct FocusPaneEntry {
    pub id: SharedString,
    pub label: SharedString,
    pub handle: FocusHandle,
}

/// Global ordered registry of focusable workspace regions cycled by `F6` / `Shift+F6`.
#[derive(Default)]
pub struct FocusPaneRegistry {
    panes: Vec<FocusPaneEntry>,
}

impl Global for FocusPaneRegistry {}

impl FocusPaneRegistry {
    pub fn ensure(cx: &mut App) {
        if !cx.has_global::<FocusPaneRegistry>() {
            cx.set_global(FocusPaneRegistry::default());
        }
    }

    pub fn register_or_update(
        &mut self,
        id: SharedString,
        label: SharedString,
        handle: FocusHandle,
    ) {
        if let Some(existing) = self.panes.iter_mut().find(|entry| entry.id == id) {
            existing.label = label;
            existing.handle = handle;
        } else {
            self.panes.push(FocusPaneEntry { id, label, handle });
        }
    }

    pub fn unregister(&mut self, id: &str) {
        self.panes.retain(|entry| entry.id.as_ref() != id);
    }

    pub fn clear(&mut self) {
        self.panes.clear();
    }

    pub fn panes(&self) -> &[FocusPaneEntry] {
        &self.panes
    }

    pub fn active_pane_id(&self, window: &Window, cx: &App) -> Option<SharedString> {
        self.panes
            .iter()
            .find(|e| e.handle.is_focused(window) || e.handle.contains_focused(window, cx))
            .map(|e| e.id.clone())
    }

    /// Advances focus to the next (`forward == true`) or previous (`forward == false`)
    /// registered pane, returning the newly focused pane's `id`.
    pub fn cycle_focus(forward: bool, window: &mut Window, cx: &mut App) -> Option<SharedString> {
        let target = {
            let reg = cx.try_global::<FocusPaneRegistry>()?;
            let len = reg.panes.len();
            if len == 0 {
                return None;
            }
            let current_idx = reg
                .panes
                .iter()
                .position(|e| e.handle.is_focused(window) || e.handle.contains_focused(window, cx));
            let next_idx = match current_idx {
                Some(idx) if forward => (idx + 1) % len,
                Some(idx) => (idx + len - 1) % len,
                None if forward => 0,
                None => len - 1,
            };
            let entry = &reg.panes[next_idx];
            (entry.id.clone(), entry.handle.clone())
        };

        window.focus(&target.1, cx);
        Some(target.0)
    }
}

/// Convenience constructor wrapping `child` in a named [`FocusScope`].
pub fn focus_scope(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    child: impl IntoElement,
) -> FocusScope {
    FocusScope::new(id, label).child(child)
}

/// Declarative region wrapper that registers a pane in [`FocusPaneRegistry`],
/// tracks a [`FocusHandle`], and handles `F6` / `Shift+F6` pane cycling actions.
#[derive(IntoElement)]
pub struct FocusScope {
    id: SharedString,
    label: SharedString,
    handle: Option<FocusHandle>,
    style: StyleRefinement,
    children: Vec<AnyElement>,
}

impl FocusScope {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            handle: None,
            style: StyleRefinement::default(),
            children: Vec::new(),
        }
    }

    pub fn with_child(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        child: impl IntoElement,
    ) -> Self {
        Self::new(id, label).child(child)
    }

    pub fn focus_handle(mut self, handle: &FocusHandle) -> Self {
        self.handle = Some(handle.clone());
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.children.push(child.into_any_element());
        self
    }
}

impl Styled for FocusScope {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for FocusScope {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for FocusScope {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        ensure_focus_keybindings(cx);

        let handle = match self.handle {
            Some(h) => h,
            None => {
                let key = ElementId::Name(format!("{}::focus_scope", self.id).into());
                window.use_keyed_state(key, cx, |_, cx| cx.focus_handle()).read(cx).clone()
            }
        };

        FocusPaneRegistry::ensure(cx);
        cx.global_mut::<FocusPaneRegistry>().register_or_update(
            self.id.clone(),
            self.label,
            handle.clone(),
        );

        let handle_for_click = handle.clone();
        let mut root = div();
        *root.style() = self.style;

        root.id(ElementId::Name(self.id))
            .track_focus(&handle)
            .tab_group()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                if !window.default_prevented() && !handle_for_click.contains_focused(window, cx) {
                    window.focus(&handle_for_click, cx);
                }
            })
            .on_action(|_: &FocusNextPane, window, cx| {
                cx.stop_propagation();
                let _ = FocusPaneRegistry::cycle_focus(true, window, cx);
            })
            .on_action(|_: &FocusPrevPane, window, cx| {
                cx.stop_propagation();
                let _ = FocusPaneRegistry::cycle_focus(false, window, cx);
            })
            .children(self.children)
    }
}
