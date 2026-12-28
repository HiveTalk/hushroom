//! A small window that says the keychain is being waited for.
//!
//! The keychain is asked before the main window exists, because the window
//! starts by looking for a saved account. The system may answer at once, or
//! put a prompt of its own in front of the person and wait. While that takes
//! more than a moment there would be nothing of Hushroom on screen, so this
//! window says what is happening. It is not a time limit: the person may be
//! typing a password.

use std::{cell::RefCell, rc::Rc, time::Duration};

use gpui::{
    AsyncApp, Bounds, Context, FontWeight, Render, Size, Task, TitlebarOptions, Window,
    WindowBounds, WindowHandle, WindowOptions, div, prelude::*, px,
};

use crate::ui::theme::HushroomPalette;

/// The notice, shown or still to come. Dropping it without [`Notice::close`]
/// leaves a shown window open.
pub struct Notice {
    shown: Rc<RefCell<Option<WindowHandle<Waiting>>>>,
    _timer: Task<()>,
}

/// Shows the notice once `delay` has passed, unless it is closed first.
pub fn after(delay: Duration, cx: &AsyncApp) -> Notice {
    let shown = Rc::new(RefCell::new(None));
    let slot = shown.clone();
    let timer = cx.spawn(async move |cx| {
        cx.background_executor().timer(delay).await;
        match open(cx).await {
            Ok(window) => *slot.borrow_mut() = Some(window),
            Err(error) => tracing::warn!(%error, "could not show the keychain notice"),
        }
    });
    Notice {
        shown,
        _timer: timer,
    }
}

impl Notice {
    /// Takes the notice away, or keeps it from coming. Call it once the main
    /// window is open: where closing the last window ends the program, this
    /// one must not be the last.
    pub fn close(self, cx: &mut AsyncApp) {
        let Notice { shown, _timer } = self;
        drop(_timer);
        if let Some(window) = shown.borrow_mut().take() {
            // An error means the person closed it already.
            let _ = window.update(cx, |_, window, _| window.remove_window());
        }
    }
}

async fn open(cx: &mut AsyncApp) -> anyhow::Result<WindowHandle<Waiting>> {
    cx.update(|cx| {
        let bounds = Bounds::centered(None, Size::new(px(460.0), px(200.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                is_resizable: false,
                titlebar: Some(TitlebarOptions {
                    title: Some("Hushroom".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |_, cx| cx.new(|_| Waiting),
        )
    })
    .await
}

struct Waiting;

impl Render for Waiting {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.global::<HushroomPalette>().clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_center()
            .gap_2()
            .px_6()
            .bg(p.panel)
            .text_color(p.text)
            .child(
                div()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Waiting for the system keychain"),
            )
            .child(div().text_sm().text_color(p.secondary).child(
                "Hushroom keeps the key to your saved account there. If your system is \
                 asking for a password or for permission, answer it and Hushroom opens.",
            ))
    }
}
