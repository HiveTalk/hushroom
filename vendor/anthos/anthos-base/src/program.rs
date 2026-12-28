//! Elm-style `State` + `Msg` + `Command` + `Scope` + `ComponentView` application runtime
//! eliminating manual `window.use_keyed_state`, closure entity cloning, and `cx.notify()` sprawl.

use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use gpui::{
    px, AnyElement, App, AppContext, Bounds, ClickEvent, Context, ElementId, Entity, IntoElement,
    Pixels, Render, SharedString, Size, TitlebarOptions, Window, WindowBounds, WindowHandle,
    WindowOptions,
};

use crate::root::{open_root_window, Root};

/// Declarative window configuration for launching an Anthos application or sub-window.
#[derive(Clone, Debug)]
pub struct AppConfig {
    pub title: SharedString,
    pub initial_size: Size<Pixels>,
    pub min_size: Size<Pixels>,
    pub centered: bool,
}

impl AppConfig {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            initial_size: Size::new(px(1280.0), px(820.0)),
            min_size: Size::new(px(320.0), px(420.0)),
            centered: true,
        }
    }

    pub fn size(mut self, width: Pixels, height: Pixels) -> Self {
        self.initial_size = Size::new(width, height);
        self
    }

    pub fn min_size(mut self, width: Pixels, height: Pixels) -> Self {
        self.min_size = Size::new(width, height);
        self
    }

    pub fn centered(mut self, centered: bool) -> Self {
        self.centered = centered;
        self
    }

    pub fn into_window_options(self, cx: &mut App) -> WindowOptions {
        let bounds = Bounds::centered(None, self.initial_size, cx);
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(self.min_size),
            titlebar: Some(TitlebarOptions {
                title: Some(self.title),
                appears_transparent: false,
                traffic_light_position: None,
            }),
            ..Default::default()
        }
    }
}

impl From<&'static str> for AppConfig {
    fn from(title: &'static str) -> Self {
        Self::new(title)
    }
}

impl From<String> for AppConfig {
    fn from(title: String) -> Self {
        Self::new(title)
    }
}

impl From<SharedString> for AppConfig {
    fn from(title: SharedString) -> Self {
        Self::new(title)
    }
}

/// Side effect returned from `boot` or `update` callbacks cleanly outside `render`.
#[must_use = "Return `Command` from `boot` or `update` (or return `Command::None`)."]
pub enum Command<M: 'static> {
    None,
    Emit(M),
    Perform(Pin<Box<dyn Future<Output = M> + 'static>>),
    Batch(Vec<Command<M>>),
}

impl<M: 'static> Default for Command<M> {
    fn default() -> Self {
        Self::None
    }
}

impl<M: 'static> Command<M> {
    pub fn none() -> Self {
        Self::None
    }

    pub fn msg(msg: M) -> Self {
        Self::Emit(msg)
    }

    pub fn perform<A: 'static>(
        future: impl Future<Output = A> + 'static,
        map: impl FnOnce(A) -> M + 'static,
    ) -> Self {
        Self::Perform(Box::pin(async move { map(future.await) }))
    }

    pub fn batch(cmds: impl IntoIterator<Item = Command<M>>) -> Self {
        let mut flat = Vec::new();
        for cmd in cmds {
            match cmd {
                Self::None => {}
                Self::Batch(inner) => flat.extend(inner),
                other => flat.push(other),
            }
        }
        if flat.is_empty() {
            Self::None
        } else if flat.len() == 1 {
            flat.pop().unwrap_or(Self::None)
        } else {
            Self::Batch(flat)
        }
    }

    pub fn map<N: 'static>(self, f: impl Fn(M) -> N + Clone + 'static) -> Command<N> {
        match self {
            Self::None => Command::None,
            Self::Emit(m) => Command::Emit(f(m)),
            Self::Perform(fut) => {
                let mapper = f;
                Command::Perform(Box::pin(async move { mapper(fut.await) }))
            }
            Self::Batch(list) => Command::Batch(
                list.into_iter()
                    .map(|c| c.map(f.clone()))
                    .collect(),
            ),
        }
    }
}

/// Cloneable message dispatcher passed into `view(&state, &ui, window, cx)`.
///
/// Replaces manual `Entity<T>` cloning and explicit `cx.notify()` calls in event handlers.
pub struct Scope<M: 'static> {
    dispatch: Rc<dyn Fn(M, &mut Window, &mut App) + 'static>,
}

impl<M: 'static> Clone for Scope<M> {
    fn clone(&self) -> Self {
        Self { dispatch: self.dispatch.clone() }
    }
}

impl<M: 'static> Scope<M> {
    pub fn new(dispatch: impl Fn(M, &mut Window, &mut App) + 'static) -> Self {
        Self { dispatch: Rc::new(dispatch) }
    }

    /// Dispatch a message immediately inside an event callback.
    pub fn send(&self, msg: M, window: &mut Window, cx: &mut App) {
        (self.dispatch)(msg, window, cx);
    }

    /// Build a zero-arg event callback `Fn(&mut Window, &mut App)` that emits `msg`.
    pub fn emit(&self, msg: M) -> impl Fn(&mut Window, &mut App) + Clone + 'static
    where
        M: Clone,
    {
        let dispatch = self.dispatch.clone();
        move |window, cx| dispatch(msg.clone(), window, cx)
    }

    /// Build a click handler `Fn(&ClickEvent, &mut Window, &mut App)` that emits `msg`.
    pub fn click(&self, msg: M) -> impl Fn(&ClickEvent, &mut Window, &mut App) + Clone + 'static
    where
        M: Clone,
    {
        let dispatch = self.dispatch.clone();
        move |_, window, cx| dispatch(msg.clone(), window, cx)
    }

    /// Map a widget's value change `Fn(T, &mut Window, &mut App)` directly into `M`.
    pub fn bind<T: 'static>(
        &self,
        map: impl Fn(T) -> M + Clone + 'static,
    ) -> impl Fn(T, &mut Window, &mut App) + Clone + 'static {
        let dispatch = self.dispatch.clone();
        move |val, window, cx| dispatch(map(val), window, cx)
    }

    /// Project a child `Scope<C>` whose messages are mapped up into `M`.
    pub fn map<C: 'static>(&self, map: impl Fn(C) -> M + Clone + 'static) -> Scope<C> {
        let dispatch = self.dispatch.clone();
        Scope::new(move |child_msg, window, cx| dispatch(map(child_msg), window, cx))
    }
}

type UpdateFn<S, M> = Rc<dyn Fn(&mut S, M, &mut Window, &mut App) -> Command<M> + 'static>;
type ViewFn<S, M> = Rc<dyn Fn(&S, &Scope<M>, &mut Window, &mut App) -> AnyElement + 'static>;

/// Stateful GPUI `Render` view hosting a pure `State` + `Msg` + `update` + `view` loop.
///
/// Can be mounted directly inside existing GPUI views (`div().child(component_view)`) or
/// launched as a standalone window via [`open_program_window`] / `anthos_kit::run`.
pub struct ComponentView<S: 'static, M: 'static> {
    state: S,
    update: UpdateFn<S, M>,
    view: ViewFn<S, M>,
}

impl<S: 'static, M: 'static> ComponentView<S, M> {
    /// Create a live [`Entity<ComponentView<S, M>>`] inside a `Window`.
    pub fn new<V: IntoElement>(
        boot: impl FnOnce(&mut Window, &mut App) -> (S, Command<M>),
        update: impl Fn(&mut S, M, &mut Window, &mut App) -> Command<M> + 'static,
        view: impl Fn(&S, &Scope<M>, &mut Window, &mut App) -> V + 'static,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let (initial, boot_cmd) = boot(window, cx);
        let update_rc: UpdateFn<S, M> = Rc::new(update);
        let view_rc: ViewFn<S, M> = Rc::new(move |s, scope, w, app| view(s, scope, w, app).into_any_element());
        let entity = cx.new(|_| Self {
            state: initial,
            update: update_rc,
            view: view_rc,
        });
        Self::run_command(&entity, boot_cmd, window, cx);
        entity
    }

    /// Acquire or initialize a [`ComponentView`] anchored to `id` inside a render tree.
    pub fn keyed<V: IntoElement>(
        id: impl Into<ElementId>,
        boot: impl FnOnce(&mut Window, &mut App) -> (S, Command<M>),
        update: impl Fn(&mut S, M, &mut Window, &mut App) -> Command<M> + 'static,
        view: impl Fn(&S, &Scope<M>, &mut Window, &mut App) -> V + 'static,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let holder = window.use_keyed_state((id.into(), "anthos_component_view"), cx, |win, cx| {
            Self::new(boot, update, view, win, cx)
        });
        holder.read(cx).clone()
    }

    pub fn state(&self) -> &S {
        &self.state
    }

    pub fn dispatch_on(entity: &Entity<Self>, msg: M, window: &mut Window, cx: &mut App) {
        let cmd = entity.update(cx, |this, cx| {
            let updater = this.update.clone();
            let cmd = updater(&mut this.state, msg, window, cx);
            cx.notify();
            cmd
        });
        Self::run_command(entity, cmd, window, cx);
    }

    fn run_command(entity: &Entity<Self>, cmd: Command<M>, window: &mut Window, cx: &mut App) {
        match cmd {
            Command::None => {}
            Command::Emit(msg) => {
                let ent = entity.clone();
                window.defer(cx, move |win, app| {
                    Self::dispatch_on(&ent, msg, win, app);
                });
            }
            Command::Perform(fut) => {
                let weak = entity.downgrade();
                window
                    .spawn(cx, async move |cx| {
                        let msg = fut.await;
                        let _ = cx.update(|win, app| {
                            if let Some(ent) = weak.upgrade() {
                                Self::dispatch_on(&ent, msg, win, app);
                            }
                        });
                    })
                    .detach();
            }
            Command::Batch(cmds) => {
                for c in cmds {
                    Self::run_command(entity, c, window, cx);
                }
            }
        }
    }
}

impl<S: 'static, M: 'static> Render for ComponentView<S, M> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ent = cx.entity();
        let scope = Scope::new(move |msg, win, app| {
            Self::dispatch_on(&ent, msg, win, app);
        });
        (self.view)(&self.state, &scope, window, cx)
    }
}

/// Opens a root window hosting a [`ComponentView<S, M>`] inside [`Root`].
pub fn open_program_window<S, M, V>(
    config: impl Into<AppConfig>,
    cx: &mut App,
    boot: impl FnOnce(&mut Window, &mut App) -> (S, Command<M>) + 'static,
    update: impl Fn(&mut S, M, &mut Window, &mut App) -> Command<M> + 'static,
    view: impl Fn(&S, &Scope<M>, &mut Window, &mut App) -> V + 'static,
) -> gpui::Task<gpui::Result<WindowHandle<Root>>>
where
    S: 'static,
    M: 'static,
    V: IntoElement,
{
    let opts = config.into().into_window_options(cx);
    open_root_window(opts, cx, |window, cx| {
        let child = ComponentView::new(boot, update, view, window, cx);
        ProgramHostWrapper { child }
    })
}

struct ProgramHostWrapper<S: 'static, M: 'static> {
    child: Entity<ComponentView<S, M>>,
}

impl<S: 'static, M: 'static> Render for ProgramHostWrapper<S, M> {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.child.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_config_defaults_and_command_combinators_work() {
        let cfg = AppConfig::from("Demo")
            .size(px(1024.0), px(720.0))
            .min_size(px(360.0), px(480.0));
        assert_eq!(cfg.title.as_ref(), "Demo");
        assert_eq!(cfg.initial_size.width, px(1024.0));
        assert_eq!(cfg.min_size.width, px(360.0));

        let empty: Command<i32> = Command::batch([Command::None, Command::None]);
        assert!(matches!(empty, Command::None));

        let single: Command<i32> = Command::batch([Command::None, Command::msg(7)]).map(|n| n * 2);
        assert!(matches!(single, Command::Emit(14)));
    }
}
