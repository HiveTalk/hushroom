//! The caption editor for a file waiting in the composer, as cordn.net's
//! caption sheet has it: clicking a staged file opens it under the files.
//! The first file sent as a file of its own takes the draft for its caption,
//! so its editor writes the draft; every later file has a caption of its own.
//! Enter starts a new line: sending stays with the composer.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, Entity, FontWeight, KeyDownEvent, Window, div, img, prelude::*, px,
    rems,
};
use hushroom_core::{application::Action, chat};
use kit::icons::{Icon, Lucide};
use kit::primitives::Side;
use kit::text::{Input, InputState};
use kit::ui::{Button, ButtonSize, ButtonVariant, Text};

use crate::ui::{store::HushroomStore, theme::HushroomPalette, views::common::icon_btn};

/// The staged file whose caption is open: its room, and its path, which
/// keeps naming it when a file before it is taken out.
#[derive(Clone, Default)]
struct Open(Option<(String, PathBuf)>);

/// The editor's state, kept by the window between frames.
#[derive(Clone)]
pub struct CaptionEditor {
    open: Entity<Open>,
    input: Entity<InputState>,
}

impl CaptionEditor {
    pub fn get(store: &Entity<HushroomStore>, window: &mut Window, cx: &mut App) -> Self {
        let open = window.use_keyed_state("staged-caption-open", cx, |_, _| Open::default());
        let open_for_input = open.clone();
        let store = store.downgrade();
        let input = window.use_keyed_state("staged-caption-input", cx, move |_, cx| {
            let mut state = InputState::new(cx);
            state.multiline = true;
            state.min_rows = 2;
            state.on_change = Some(Arc::new(move |text, _, cx| {
                let Some((_, path)) = open_for_input.read(cx).0.clone() else {
                    return;
                };
                let _ = store.update(cx, |store, cx| write_caption(store, &path, text, cx));
            }));
            state
        });
        Self { open, input }
    }

    /// Opens the caption of the staged file at `path` of `room`.
    pub fn open(
        &self,
        store: &Entity<HushroomStore>,
        room: &str,
        path: PathBuf,
        window: &mut Window,
        cx: &mut App,
    ) {
        let text = {
            let store = store.read(cx);
            let staged = store.app.state.staged();
            staged
                .iter()
                .position(|file| file.path == path)
                .map(|index| caption_text(store, staged, index, cx))
                .unwrap_or_default()
        };
        self.open.update(cx, |open, cx| {
            open.0 = Some((room.to_owned(), path));
            cx.notify();
        });
        self.input
            .update(cx, |input, cx| input.set_content(text, cx));
        let focus = self.input.read(cx).focus_handle.clone();
        window.focus(&focus, cx);
    }

    fn close(&self, store: &Entity<HushroomStore>, window: &mut Window, cx: &mut App) {
        self.open.update(cx, |open, cx| {
            open.0 = None;
            cx.notify();
        });
        let focus = store.read(cx).composer_input.read(cx).focus_handle.clone();
        window.focus(&focus, cx);
    }

    /// The editor under the staged files, while one of the open room's is
    /// open. It closes itself once its file is sent, taken out or shrunk
    /// inline, or another room opens.
    pub fn render(
        &self,
        store: &Entity<HushroomStore>,
        room: &str,
        staged: &[chat::Staged],
        p: &HushroomPalette,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let (open_room, path) = self.open.read(cx).0.clone()?;
        let index = (open_room == room)
            .then(|| staged.iter().position(|file| file.path == path))
            .flatten()
            .filter(|&index| !staged[index].shrink_inline);
        let Some(index) = index else {
            self.open.update(cx, |open, _| open.0 = None);
            return None;
        };
        let file = &staged[index];
        let is_draft = chat::draft_caption_index(staged) == Some(index);

        // Typing in the composer changes the first file's caption too, and
        // taking a file out can hand this one the draft: show what it sends.
        let text = caption_text(store.read(cx), staged, index, cx);
        self.input.update(cx, |input, cx| {
            if input.marked_range.is_none() && input.content.as_ref() != text {
                input.set_content(text, cx);
            }
        });

        let order: Vec<usize> = staged
            .iter()
            .enumerate()
            .filter(|(_, file)| !file.shrink_inline)
            .map(|(index, _)| index)
            .collect();
        let at = order.iter().position(|&i| i == index).unwrap_or(0);
        let step = |target: Option<&usize>, id: &str, icon: Lucide, tip: &str| match target
            .map(|&i| staged[i].path.clone())
        {
            Some(path) => {
                let (editor, store, room) = (self.clone(), store.clone(), room.to_owned());
                icon_btn(id.to_owned(), icon, tip.to_owned(), false, Side::Top, p, {
                    move |window, cx| editor.open(&store, &room, path.clone(), window, cx)
                })
            }
            None => div()
                .w(px(28.0))
                .h(px(28.0))
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(icon).size(px(15.5)).color(p.faint))
                .into_any_element(),
        };
        let previous = step(
            at.checked_sub(1).and_then(|at| order.get(at)),
            "staged-caption-prev",
            Lucide::ChevronLeft,
            "Previous file",
        );
        let next = step(
            order.get(at + 1),
            "staged-caption-next",
            Lucide::ChevronRight,
            "Next file",
        );

        let thumb = if file.image {
            store.read(cx).images.staged_thumbnail(&file.path)
        } else {
            None
        };
        let (editor_esc, store_esc) = (self.clone(), store.clone());
        let (editor_done, store_done) = (self.clone(), store.clone());
        Some(
            div()
                .id("staged-caption-editor")
                .w_full()
                .p_2()
                .bg(p.panel)
                .border_b_1()
                .border_color(p.line)
                .flex()
                .gap_2()
                .on_key_down(move |event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        editor_esc.close(&store_esc, window, cx);
                    }
                })
                .child(
                    div()
                        .size(px(56.0))
                        .flex_shrink_0()
                        .rounded(p.scaled_radius(rems(0.375)))
                        .bg(p.sunken)
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(match thumb {
                            Some(picture) => img(picture)
                                .size_full()
                                .object_fit(gpui::ObjectFit::Cover)
                                .into_any_element(),
                            None => Icon::new(Lucide::File)
                                .size(px(22.0))
                                .color(p.muted)
                                .into_any_element(),
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .items_baseline()
                                        .gap_2()
                                        .child(
                                            div()
                                                .min_w_0()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(p.text)
                                                .truncate()
                                                .child(file.name.clone()),
                                        )
                                        .child(
                                            Text::metric(chat::file_size(file.size))
                                                .text_size(px(10.0))
                                                .color(p.muted),
                                        ),
                                )
                                .when(order.len() > 1, |row| {
                                    row.child(previous)
                                        .child(
                                            Text::metric(format!("{} / {}", at + 1, order.len()))
                                                .text_size(px(10.5))
                                                .color(p.muted),
                                        )
                                        .child(next)
                                })
                                .child(
                                    Button::new("staged-caption-done", "Done")
                                        .size(ButtonSize::Sm)
                                        .variant(ButtonVariant::Secondary)
                                        .on_click(move |_, window, cx| {
                                            editor_done.close(&store_done, window, cx);
                                        }),
                                ),
                        )
                        .child(
                            div().w_full().text_size(px(13.0)).child(
                                Input::new("staged-caption-input")
                                    .state(&self.input)
                                    .placeholder(if order.len() > 1 {
                                        "Add a caption for this file…"
                                    } else {
                                        "Add a caption…"
                                    }),
                            ),
                        )
                        .when(is_draft, |column| {
                            column.child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(p.muted)
                                    .child("This caption is the message you're writing."),
                            )
                        }),
                )
                .into_any_element(),
        )
    }
}

/// What the staged file at `index` is sent with: the composer's text for the
/// file the draft captions, its own caption for the rest.
fn caption_text(store: &HushroomStore, staged: &[chat::Staged], index: usize, cx: &App) -> String {
    if chat::draft_caption_index(staged) == Some(index) {
        store.composer_input.read(cx).content.to_string()
    } else {
        staged[index].caption.clone()
    }
}

/// Keeps what's typed in the editor as the caption of the file at `path`.
fn write_caption(
    store: &mut HushroomStore,
    path: &PathBuf,
    text: String,
    cx: &mut Context<HushroomStore>,
) {
    let staged = store.app.state.staged();
    let Some(index) = staged.iter().position(|file| &file.path == path) else {
        return;
    };
    if chat::draft_caption_index(staged) == Some(index) {
        store
            .composer_input
            .update(cx, |input, cx| input.set_content(text.clone(), cx));
        store.dispatch(Action::SetDraft(text), cx);
    } else {
        store.dispatch(Action::SetStagedCaption(index, text), cx);
    }
}
