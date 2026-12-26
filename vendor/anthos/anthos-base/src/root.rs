//! Window [`Root`] shell and `R1`-isolated [`OverlayHost`].
//!
//! Architecture guardrail: [`Root`] mounts [`OverlayHost`] as an independent child `Entity`
//! without subscribing to its notifications (`R1` isolation). Updating dialogs, sheets,
//! popovers, or banners calls `cx.notify()` strictly on [`OverlayHost`], keeping the root
//! view and heavy application content untouched at zero idle cost.

use std::collections::HashMap;
use std::sync::Arc;

use anthos_core::{verify_text_system, ActiveAppSettings, ActiveTheme};
use anthos_primitives::slot_id;
use gpui::{
    div, prelude::*, AnyElement, AnyView, App, Context, ElementId, Entity, Global, IntoElement,
    MouseButton, Render, WeakEntity, Window, WindowHandle, WindowId, WindowOptions,
};

/// Single layer entry rendered inside [`OverlayHost`].
#[derive(Clone)]
pub struct OverlayEntry {
    pub id: ElementId,
    pub priority: u16,
    pub builder: Arc<dyn Fn(&mut Window, &mut App) -> AnyElement + 'static>,
}

impl OverlayEntry {
    pub fn new(
        id: impl Into<ElementId>,
        priority: u16,
        builder: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        Self { id: id.into(), priority, builder: Arc::new(builder) }
    }
}

/// Entity-isolated overlay host mounted inside [`Root`].
#[derive(Default)]
pub struct OverlayHost {
    entries: Vec<OverlayEntry>,
}

impl OverlayHost {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn upsert(&mut self, entry: OverlayEntry, cx: &mut Context<Self>) {
        if let Some(existing) = self.entries.iter_mut().find(|e| e.id == entry.id) {
            *existing = entry;
        } else {
            self.entries.push(entry);
        }
        cx.notify();
    }

    pub fn remove(&mut self, id: &ElementId, cx: &mut Context<Self>) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| &e.id != id);
        if self.entries.len() != before {
            cx.notify();
            true
        } else {
            false
        }
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if !self.entries.is_empty() {
            self.entries.clear();
            cx.notify();
        }
    }
}

impl Render for OverlayHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.entries.is_empty() {
            return div().into_any_element();
        }
        let mut sorted: Vec<OverlayEntry> = self.entries.clone();
        sorted.sort_by_key(|e| e.priority);

        let host_id: ElementId = "anthos_overlay_host".into();
        div()
            .id(slot_id(&host_id, "layer"))
            .size_0()
            .children(sorted.into_iter().map(|entry| (entry.builder)(window, cx)))
            .into_any_element()
    }
}

#[derive(Default)]
struct OverlayRegistry(HashMap<WindowId, WeakEntity<OverlayHost>>);

impl Global for OverlayRegistry {}

/// Root GPUI window wrapper managing theme chrome, `rem` scale, unhandled click blur,
/// and the isolated [`OverlayHost`].
pub struct Root {
    content: AnyView,
    overlay_host: Entity<OverlayHost>,
}

impl Root {
    pub fn new(content: impl Into<AnyView>, window: &Window, cx: &mut Context<Self>) -> Self {
        let overlay_host = cx.new(|_| OverlayHost::new());
        let win_id = window.window_handle().window_id();
        if !cx.has_global::<OverlayRegistry>() {
            cx.set_global(OverlayRegistry::default());
        }
        cx.global_mut::<OverlayRegistry>()
            .0
            .insert(win_id, overlay_host.downgrade());

        Self { content: content.into(), overlay_host }
    }

    pub fn overlay_host(&self) -> &Entity<OverlayHost> {
        &self.overlay_host
    }

    /// Runs `f` directly against the window's isolated [`OverlayHost`] (`R1` invalidation only).
    pub fn update_overlays(
        window: &Window,
        cx: &mut App,
        f: impl FnOnce(&mut OverlayHost, &mut Context<OverlayHost>),
    ) -> bool {
        let win_id = window.window_handle().window_id();
        let weak = cx
            .try_global::<OverlayRegistry>()
            .and_then(|reg| reg.0.get(&win_id).cloned());
        let Some(weak) = weak else {
            return false;
        };
        if let Some(host) = weak.upgrade() {
            host.update(cx, f);
            true
        } else {
            if cx.has_global::<OverlayRegistry>() {
                cx.global_mut::<OverlayRegistry>().0.remove(&win_id);
            }
            false
        }
    }

    pub fn upsert_overlay(
        id: impl Into<ElementId>,
        priority: u16,
        builder: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
        window: &Window,
        cx: &mut App,
    ) -> bool {
        let entry = OverlayEntry::new(id, priority, builder);
        Self::update_overlays(window, cx, |host, cx| host.upsert(entry, cx))
    }

    pub fn remove_overlay(id: &ElementId, window: &Window, cx: &mut App) -> bool {
        Self::update_overlays(window, cx, |host, cx| {
            host.remove(id, cx);
        })
    }
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let app_cfg = cx.app_settings().clone();
        window.set_rem_size(app_cfg.ui_scale.rem_pixels());
        let theme = cx.theme().clone();

        div()
            .id("anthos_root_shell")
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                if !window.default_prevented() {
                    window.blur(cx);
                }
            })
            .child(self.content.clone())
            .child(self.overlay_host.clone())
    }
}

/// Opens a new window wrapped in [`Root`] after verifying font/text system readiness.
pub fn open_root_window<V: 'static + Render>(
    options: WindowOptions,
    cx: &mut App,
    build_view: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) -> gpui::Task<gpui::Result<WindowHandle<Root>>> {
    cx.open_window(options, move |window, cx| {
        let _ = verify_text_system(window);
        let view = cx.new(|cx| build_view(window, cx));
        cx.new(|cx| Root::new(view, window, cx))
    })
}
