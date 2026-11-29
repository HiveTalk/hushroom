use std::sync::Arc;
use std::time::Duration;

use gpui::{App, Global, SharedString, WeakEntity, Window};

use super::ToastHostView;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ToastVariant {
    #[default]
    Default,
    Success,
    Destructive,
    Info,
}

#[derive(Clone)]
pub struct ToastAction {
    pub label: SharedString,
    pub on_click: Arc<dyn Fn(&mut Window, &mut App) + 'static>,
}

#[derive(Clone)]
pub struct ToastData {
    pub id: u64,
    pub title: SharedString,
    pub description: Option<SharedString>,
    pub variant: ToastVariant,
    pub action: Option<ToastAction>,
    remaining_ms: u64,
}

#[derive(Default)]
pub struct ToastStore {
    next_id: u64,
    toasts: Vec<ToastData>,
    hovered: bool,
    ticker_running: bool,
    hosts: Vec<WeakEntity<ToastHostView>>,
}

impl Global for ToastStore {}

impl ToastStore {
    const DEFAULT_DURATION_MS: u64 = 4200;
    const TICK_MS: u64 = 80;
    const MAX_VISIBLE: usize = 4;

    fn ensure(cx: &mut App) {
        if !cx.has_global::<ToastStore>() {
            cx.set_global(ToastStore::default());
        }
    }

    pub(crate) fn register_host(host: WeakEntity<ToastHostView>, cx: &mut App) {
        Self::ensure(cx);
        let store = cx.global_mut::<ToastStore>();
        store.hosts.retain(|h| h.upgrade().is_some());
        if !store
            .hosts
            .iter()
            .any(|h| h.entity_id() == host.entity_id())
        {
            store.hosts.push(host);
        }
    }

    fn notify_hosts(cx: &mut App) {
        if !cx.has_global::<ToastStore>() {
            return;
        }
        let hosts = {
            let store = cx.global_mut::<ToastStore>();
            store.hosts.retain(|h| h.upgrade().is_some());
            store.hosts.clone()
        };
        let mut live_notified = 0usize;
        for weak in hosts {
            if let Some(ent) = weak.upgrade() {
                ent.update(cx, |_, cx| cx.notify());
                live_notified += 1;
            }
        }
        if live_notified == 0 {
            cx.refresh_windows();
        }
    }

    pub fn push_with(
        title: impl Into<SharedString>,
        description: Option<impl Into<SharedString>>,
        variant: ToastVariant,
        action: Option<ToastAction>,
        cx: &mut App,
    ) -> u64 {
        Self::ensure(cx);
        let (id, start_ticker) = {
            let store = cx.global_mut::<ToastStore>();
            store.next_id += 1;
            let id = store.next_id;
            store.toasts.push(ToastData {
                id,
                title: title.into(),
                description: description.map(Into::into),
                variant,
                action,
                remaining_ms: Self::DEFAULT_DURATION_MS,
            });
            let start = !store.ticker_running;
            if start {
                store.ticker_running = true;
            }
            (id, start)
        };

        if start_ticker {
            cx.spawn(async move |cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(Self::TICK_MS))
                        .await;
                    let keep_going = cx.update(|cx| Self::tick(Self::TICK_MS, cx));
                    if !keep_going {
                        break;
                    }
                }
            })
            .detach();
        }

        Self::notify_hosts(cx);
        id
    }

    pub fn push(
        title: impl Into<SharedString>,
        description: Option<impl Into<SharedString>>,
        variant: ToastVariant,
        cx: &mut App,
    ) -> u64 {
        Self::push_with(title, description, variant, None, cx)
    }

    fn tick(delta_ms: u64, cx: &mut App) -> bool {
        if !cx.has_global::<ToastStore>() {
            return false;
        }
        let (expired_any, still_has_toasts) = {
            let store = cx.global_mut::<ToastStore>();
            if store.toasts.is_empty() {
                store.ticker_running = false;
                return false;
            }
            if store.hovered {
                return true;
            }
            let before = store.toasts.len();
            for t in &mut store.toasts {
                t.remaining_ms = t.remaining_ms.saturating_sub(delta_ms);
            }
            store.toasts.retain(|t| t.remaining_ms > 0);
            let after = store.toasts.len();
            if after == 0 {
                store.ticker_running = false;
            }
            (after != before, after > 0)
        };

        if expired_any {
            Self::notify_hosts(cx);
        }
        still_has_toasts
    }

    pub fn set_hovered(hovered: bool, cx: &mut App) {
        Self::ensure(cx);
        cx.global_mut::<ToastStore>().hovered = hovered;
    }

    pub fn dismiss(id: u64, cx: &mut App) {
        Self::ensure(cx);
        let before = cx.global::<ToastStore>().toasts.len();
        cx.global_mut::<ToastStore>().toasts.retain(|t| t.id != id);
        if cx.global::<ToastStore>().toasts.len() != before {
            Self::notify_hosts(cx);
        }
    }

    pub fn list(cx: &App) -> Vec<ToastData> {
        cx.try_global::<ToastStore>()
            .map(|s| {
                let len = s.toasts.len();
                let skip = len.saturating_sub(Self::MAX_VISIBLE);
                s.toasts.iter().skip(skip).cloned().collect()
            })
            .unwrap_or_default()
    }
}

/// Trigger a default toast.
pub fn toast(title: impl Into<SharedString>, cx: &mut App) -> u64 {
    ToastStore::push(title, None::<SharedString>, ToastVariant::Default, cx)
}

/// Trigger an informational toast.
pub fn toast_info(
    title: impl Into<SharedString>,
    desc: Option<impl Into<SharedString>>,
    cx: &mut App,
) -> u64 {
    ToastStore::push(title, desc, ToastVariant::Info, cx)
}

/// Trigger a success toast.
pub fn toast_success(
    title: impl Into<SharedString>,
    desc: Option<impl Into<SharedString>>,
    cx: &mut App,
) -> u64 {
    ToastStore::push(title, desc, ToastVariant::Success, cx)
}

/// Trigger a destructive toast.
pub fn toast_error(
    title: impl Into<SharedString>,
    desc: Option<impl Into<SharedString>>,
    cx: &mut App,
) -> u64 {
    ToastStore::push(title, desc, ToastVariant::Destructive, cx)
}

/// Trigger a toast with an interactive action button (e.g. `"Undo"`).
pub fn toast_action(
    title: impl Into<SharedString>,
    desc: Option<impl Into<SharedString>>,
    action_label: impl Into<SharedString>,
    on_action: impl Fn(&mut Window, &mut App) + 'static,
    cx: &mut App,
) -> u64 {
    ToastStore::push_with(
        title,
        desc,
        ToastVariant::Default,
        Some(ToastAction {
            label: action_label.into(),
            on_click: Arc::new(on_action),
        }),
        cx,
    )
}
