//! Root GPUI + Anthos Handbook application shell (`WorkspaceShell` + `SidebarShell`)
//! and modular view hierarchy.

pub mod activities;
pub mod calendar;
pub mod call_stage;
pub mod chat_list;
pub mod chat_markdown;
pub mod common;
pub mod composer;
pub mod dialogs;
pub mod events_page;
pub mod group_details;
pub mod header;
pub mod invite_card;
pub mod inbox;
pub mod message_row;
pub mod people_directory;
pub mod profile_card;
pub mod rail;
pub mod right_panels;
pub mod settings;
pub mod sidebar;
pub mod sign_in;
pub mod staged_caption;
pub mod timeline;
pub mod voice_waveform;
pub mod window_bar;

use kit::base::resolve_viewport;
use kit::core::ActiveTheme;
use kit::primitives::ensure_focus_keybindings;
use kit::text::ensure_input_keybindings;
use kit::ui::{Toaster, WorkspaceShell};
use gpui::{
    Context, Entity, ExternalPaths, FocusHandle, KeyDownEvent, KeyUpEvent, ModifiersChangedEvent, MouseButton,
    Render, Window, anchored, deferred, div, point, prelude::*, px,
};
use hushroom_core::application::Action;

use super::{store::HushroomStore, theme::HushroomPalette};
use crate::keybinds::{self, Key};

/// Root desktop window composing Hushroom's integrated title chrome, responsive
/// `SidebarShell` (Coordinator Rail + Scoped Sidebar), center chat stage,
/// multi-lens right inspector, floating inbox, modal dialogs, settings explorer,
/// telemetry status bar, and `Toaster`.
pub struct HushroomRootView {
    pub store: Entity<HushroomStore>,
    /// The window's own focus. A key press goes to the focused element and
    /// up through what holds it, so with nothing focused the shortcuts below
    /// (the quick switcher, the sidebar, zoom, Escape) would never be asked.
    /// The root takes the focus whenever nothing else has it.
    focus: FocusHandle,
    /// The conversation selection (`(room_id, selection_version)`) the
    /// composer was last armed for. Keying by `selection_version` means
    /// clicking even the already-open room in the sidebar puts the caret
    /// back in the composer.
    composer_focused_for: Option<(String, u64)>,
    /// Whether the composer owes the current conversation a focus hand-off
    /// once no overlay covers it and its input is mounted.
    composer_focus_pending: bool,
    /// Whether the quick switcher was open on the frame before. Its closing
    /// puts the caret back in the composer: the modal layer meant to hand
    /// the focus back is gone by then itself, being inside the dialog that
    /// closed, so nothing else would.
    switcher_was_open: bool,
    /// Whether the inbox popout was open on the frame before.
    inbox_was_open: bool,
    /// Whether the Events page was open on the frame before.
    events_was_open: bool,
}

impl HushroomRootView {
    pub fn new(store: Entity<HushroomStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        ensure_focus_keybindings(cx);
        ensure_input_keybindings(cx);
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        let focused = window.is_window_active();
        store.update(cx, |store, cx| {
            store.dispatch(Action::WindowFocused(focused), cx);
        });
        let store_for_activation = store.clone();
        cx.observe_window_activation(window, move |_, window, cx| {
            let focused = window.is_window_active();
            if !focused {
                // Keys let go in another app never say so here: Command
                // held for Cmd+Tab would stay held in every keybind.
                keybinds::handle_window_blur();
            }
            store_for_activation.update(cx, |store, cx| {
                store.dispatch(Action::WindowFocused(focused), cx);
            });
        })
        .detach();
        // The field or button that had the focus went away, as the composer
        // does when its conversation closes. Skip on Android so root focus
        // never fights GpuiInputActivity / soft-keyboard IME state.
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        cx.on_focus_lost(window, |view, window, cx| window.focus(&view.focus, cx))
            .detach();
        // Redraw when an animation on screen has its next frame due, and
        // only then: each draw shows the frames due and sets the next time.
        let clock = store.read(cx).images.clock();
        cx.spawn(async move |this, cx| {
            loop {
                let due = clock.next_due().await;
                let wait = due.saturating_duration_since(std::time::Instant::now());
                if !wait.is_zero() {
                    cx.background_executor().timer(wait).await;
                }
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            store,
            focus: cx.focus_handle(),
            composer_focused_for: None,
            composer_focus_pending: false,
            switcher_was_open: false,
            inbox_was_open: false,
            events_was_open: false,
        }
    }
}

fn handle_recorder_key(
    store: &mut HushroomStore,
    key: Option<Key>,
    pressed: bool,
    cx: &mut Context<HushroomStore>,
) -> bool {
    if !store.recording_ptt && store.recording_keybind_id.is_none() {
        return false;
    }
    let Some(k) = key else {
        return true;
    };
    if let Some(shortcut) = store.key_recorder.key(k, pressed) {
        save_recorded(store, shortcut, cx);
    }
    true
}

/// Saves the shortcut a recording ended with, as the key it was recorded for.
fn save_recorded(store: &mut HushroomStore, shortcut: keybinds::Shortcut, cx: &mut Context<HushroomStore>) {
    if store.recording_ptt {
        store.layout.push_to_talk_key = Some(shortcut);
        store.recording_ptt = false;
    } else if let Some(bid) = store.recording_keybind_id.take() {
        if let Some(binding) = store.layout.keybinds.iter_mut().find(|b| b.id == bid) {
            binding.keys = Some(shortcut);
        }
    }
    store.restart_keybinds_watcher();
    store.schedule_save_layout(cx);
    cx.notify();
}

/// The modifier keys GPUI says went down or came up, for a recording. Once
/// none is held a recording with keys in it ends at them: macOS sends no
/// key-up for a key let go while Command is held, and the recorder would
/// wait for it.
fn handle_recorder_modifiers(
    store: &mut HushroomStore,
    changes: Vec<(Key, bool)>,
    none_held: bool,
    cx: &mut Context<HushroomStore>,
) {
    for (key, down) in changes {
        handle_recorder_key(store, Some(key), down, cx);
    }
    let recording = store.recording_ptt || store.recording_keybind_id.is_some();
    if none_held
        && recording
        && !store.key_recorder.is_empty()
        && let Some(shortcut) = store.key_recorder.finish()
    {
        save_recorded(store, shortcut, cx);
    }
}

/// Whether Escape, once nothing else took it, acts on the conversation on
/// screen: one is open and no dialog, menu or picker is open over it.
fn escape_reaches_conversation(store: &HushroomStore) -> bool {
    let state = &store.app.state;
    state.selected.is_some()
        && !state.overlay_open()
        && !(store.quick_mic_open
            || store.quick_spk_open
            || store.synced_channel_dialog_room.is_some()
            || store.chess_activity_open
            || store.invite_qr_open
            || store.add_custom_emoji_open
            || store.code_snippet_open
            || store.composer_plus_open)
}

/// Width of the invisible window-edge grab frame used when the compositor
/// leaves decorating to the client — in practice Linux without server-side
/// decorations, since macOS and Windows always decorate.
const RESIZE_GRAB_PX: f32 = 6.0;

/// Which window edge or corner a point falls in, for interactive resizing —
/// the hit-test gpui's window_shadow example uses. `pos` is in window
/// coordinates, `grab` the width of the grab frame, `size` the window size.
fn resize_edge_at(
    pos: gpui::Point<gpui::Pixels>,
    grab: gpui::Pixels,
    size: gpui::Size<gpui::Pixels>,
) -> Option<gpui::ResizeEdge> {
    use gpui::ResizeEdge;
    let edge = if pos.y < grab && pos.x < grab {
        ResizeEdge::TopLeft
    } else if pos.y < grab && pos.x > size.width - grab {
        ResizeEdge::TopRight
    } else if pos.y < grab {
        ResizeEdge::Top
    } else if pos.y > size.height - grab && pos.x < grab {
        ResizeEdge::BottomLeft
    } else if pos.y > size.height - grab && pos.x > size.width - grab {
        ResizeEdge::BottomRight
    } else if pos.y > size.height - grab {
        ResizeEdge::Bottom
    } else if pos.x < grab {
        ResizeEdge::Left
    } else if pos.x > size.width - grab {
        ResizeEdge::Right
    } else {
        return None;
    };
    Some(edge)
}

impl Render for HushroomRootView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Nothing has the focus when the window opens, or once something
        // gave it up. On Android this is what lets the root Escape/Back
        // handler see key events at all: GPUI dispatches keys along the
        // focus path, and with nothing focused the path never reaches this
        // view, so Back would fall straight through to the Activity. Root
        // focus is only claimed while nothing else holds it, so a focused
        // text input (and its soft keyboard) is never disturbed.
        if window.focused(cx).is_none() {
            window.focus(&self.focus, cx);
        }
        let root_focus = self.focus.clone();
        let animate = window.is_window_active() && !cx.reduce_motion();
        self.store.read(cx).images.begin_frame(window, animate);
        let layout = self.store.read(cx).layout.clone();
        super::theme::apply_layout_globals(&layout, cx);
        window.set_rem_size(gpui::px(16.0 * layout.zoom_pct() / 100.0));
        let theme = cx.theme().clone();
        let palette = cx.global::<HushroomPalette>().clone();
        let viewport = resolve_viewport(window, cx);
        let compact_shell = common::is_compact_shell_width(viewport.width_px);
        let android_bottom_inset = if cfg!(any(target_os = "android", target_os = "ios")) {
            let ime_px = crate::platform_hooks::ime_bottom_inset_px().max(0) as f32
                / window.scale_factor().max(1.0);
            viewport.safe_area.bottom.max(ime_px)
        } else {
            0.0
        };
        let (
            signed_in,
            voice_stage_mode,
            mobile_drawer_open,
            selection,
            switcher_open,
            inbox_open,
            events_open,
            overlay_open,
            waiting_for_room,
            composer_mounts,
        ) = {
            let s = self.store.read(cx);
            let signed_in = s.app.state.account.is_some() || s.app.state.preview;
            let voice_stage_mode = s.app.state.selected_room().is_some_and(|room| {
                let in_call_here = s.app.state.voice.active()
                    && s.app.state.voice.room.as_deref() == Some(room.id.as_str());
                let chess_here = s.chess_activity_open
                    && s.chess_room_id.as_deref() == Some(room.id.as_str());
                room.voice || chess_here || (in_call_here && !s.call_stage_collapsed)
            });
            let selection = s
                .app
                .state
                .selected
                .clone()
                .map(|id| (id, s.app.state.selection_version));
            let switcher_open = s.app.state.switcher.is_some();
            let inbox_open = s.inbox_open;
            let events_open = s.events_page.is_some();
            let overlay_open = s.app.state.overlay_open() || inbox_open || events_open;
            let writable = !s.app.state.busy
                && s.app.state.shows_text()
                && s.app
                    .state
                    .selected_room()
                    .is_some_and(|room| !room.locked && !room.read_only && s.app.state.writable(room));
            let composer_mounts = signed_in && !events_open && !voice_stage_mode && writable;
            let waiting_for_room =
                selection.is_some() && (!signed_in || s.app.state.busy || !s.app.state.room_ready);
            (
                signed_in,
                voice_stage_mode,
                s.mobile_drawer_open,
                selection,
                switcher_open,
                inbox_open,
                events_open,
                overlay_open,
                waiting_for_room,
                composer_mounts,
            )
        };

        // Opening a conversation — from startup, the sidebar, the inbox, or
        // the quick switcher — or dismissing an overlay above it puts the
        // caret in its composer once the input is mounted. Not on a phone,
        // where focusing unsolicited raises the soft keyboard over half the
        // screen.
        if selection != self.composer_focused_for {
            self.composer_focused_for = selection.clone();
            self.composer_focus_pending = selection.is_some();
        }
        if (self.switcher_was_open && !switcher_open)
            || (self.inbox_was_open && !inbox_open)
            || (self.events_was_open && !events_open)
        {
            self.composer_focus_pending = selection.is_some();
        }
        self.switcher_was_open = switcher_open;
        self.inbox_was_open = inbox_open;
        self.events_was_open = events_open;

        if self.composer_focus_pending {
            if selection.is_none() || cfg!(any(target_os = "android", target_os = "ios")) {
                self.composer_focus_pending = false;
            } else if !overlay_open {
                if composer_mounts {
                    self.composer_focus_pending = false;
                    let composer_fh = self
                        .store
                        .read(cx)
                        .composer_input
                        .read(cx)
                        .focus_handle
                        .clone();
                    if !composer_fh.is_focused(window) {
                        window.focus(&composer_fh, cx);
                    }
                } else if !waiting_for_room {
                    self.composer_focus_pending = false;
                }
            }
        }

        let store_kd = self.store.clone();
        let store_ku = self.store.clone();
        let store_mc = self.store.clone();
        let store_drawer = self.store.clone();

        let body: gpui::AnyElement = if signed_in {
            let left_nav = (!compact_shell).then(|| sidebar::render_left_navigation(&self.store, window, cx));

            // The Events page, while it is open, is in the conversation's
            // place.
            let stage_and_inspector = if let Some(page) =
                events_page::render(&self.store, window, cx)
            {
                page
            } else if voice_stage_mode {
                div()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .flex()
                    .child(call_stage::render_full_call_stage_view(&self.store, window, cx))
                    .child(right_panels::render_call_chat_drawer(&self.store, window, cx))
                    .into_any_element()
            } else {
                div()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(header::render_header(&self.store, window, cx))
                    .child(
                        div()
                            .flex_1()
                            .w_full()
                            .min_w_0()
                            .min_h_0()
                            .overflow_hidden()
                            .flex()
                            .child(
                                div()
                                    .flex_1()
                                    .h_full()
                                    .min_w_0()
                                    .min_h_0()
                                    .overflow_hidden()
                                    .bg(palette.chat)
                                    .drag_over::<ExternalPaths>({
                                        let tint = palette.chat.blend(palette.accent_soft);
                                        move |style, _, _, _| style.bg(tint)
                                    })
                                    .on_drop({
                                        let store = self.store.clone();
                                        move |paths: &ExternalPaths, _, cx| {
                                            composer::stage_dropped(&store, paths, cx)
                                        }
                                    })
                                    .flex()
                                    .flex_col()
                                    .child(timeline::render_timeline(&self.store, window, cx))
                                    .child(composer::render_composer(&self.store, window, cx)),
                            )
                            .child(right_panels::render_right_panels(&self.store, window, cx)),
                    )
                    .into_any_element()
            };

            div()
                .size_full()
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .flex()
                .when_some(left_nav, |d, nav| d.child(nav))
                .child(stage_and_inspector)
                .into_any_element()
        } else {
            sign_in::render_sign_in(&self.store, window, cx)
        };

        // gpui-mobile composites overlays through the deferred draw pass, so
        // the compact drawer anchors a full-viewport layer: panel docked left,
        // scrim dismissing on tap.
        let compact_drawer_portal = (signed_in && compact_shell && mobile_drawer_open).then(|| {
            let st_drawer_close = store_drawer.clone();
            let st_drawer_content = store_drawer.clone();
            let layer_size = window.viewport_size();
            div()
                .absolute()
                .size_0()
                .child(
                    deferred(
                        anchored()
                            .position(point(px(0.0), px(0.0)))
                            .child(
                                div()
                                    .id("compact-nav-drawer-layer")
                                    .relative()
                                    .w(layer_size.width)
                                    .h(layer_size.height)
                                    .occlude()
                                    .flex()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .h_full()
                                            .child(
                                                sidebar::render_compact_navigation_drawer(
                                                    &st_drawer_content,
                                                    window,
                                                    cx,
                                                ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("compact-nav-drawer-scrim")
                                            .occlude()
                                            .flex_1()
                                            .h_full()
                                            .bg(gpui::black().opacity(0.45))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                move |_, _, cx| {
                                                    st_drawer_close.update(cx, |s, cx| {
                                                        s.mobile_drawer_open = false;
                                                        cx.notify();
                                                    });
                                                },
                                            ),
                                    ),
                            ),
                    )
                    .with_priority(90),
                )
                .into_any_element()
        });

        let mut shell = WorkspaceShell::new("hushroom-workspace-shell")
            .center(body)
            .top_bar(window_bar::render_window_bar(&self.store, window, cx));
        if let Some(status_bar) = window_bar::render_status_bar(&self.store, window, cx) {
            shell = shell.status_bar(status_bar);
        }

        let root_el = div()
            .id("hushroom-root")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .when(android_bottom_inset > 0.0, |d| {
                d.pb(gpui::px(android_bottom_inset))
            })
            .overflow_hidden()
            .flex()
            .flex_col()
            .min_w_0()
            .font_family(theme.font_sans.clone())
            .bg(palette.chat)
            .text_color(palette.text)
            .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                keybinds::handle_gpui_key(&ev.keystroke, true);

                let captured = store_kd.update(cx, |s, cx| {
                    if let Some(id) = s.recording_in_app_key {
                        // Settings is recording an in-app binding: the next
                        // full keystroke is it, a bare Escape cancels, and a
                        // modifier alone is still the shortcut being gathered.
                        if crate::ui::in_app_keys::keystroke_string(&ev.keystroke).is_none() {
                            return true;
                        }
                        s.recording_in_app_key = None;
                        let bare = ev.keystroke.modifiers == gpui::Modifiers::none();
                        if bare && ev.keystroke.key == "escape" {
                            cx.notify();
                            return true;
                        }
                        if bare && matches!(ev.keystroke.key.as_str(), "backspace" | "delete") {
                            // Backspace while recording unbinds the action.
                            s.set_in_app_keybind(id, Some(String::new()), cx);
                            cx.notify();
                            return true;
                        }
                        let Some(recorded) = crate::ui::in_app_keys::keystroke_string(&ev.keystroke)
                        else {
                            cx.notify();
                            return true;
                        };
                        let window_needs_modifier = crate::ui::in_app_keys::find(id)
                            .is_some_and(|def| def.family == crate::ui::in_app_keys::Family::Window)
                            && ev.keystroke.modifiers == gpui::Modifiers::none();
                        if window_needs_modifier {
                            kit::ui::toast_error(
                                "Window shortcuts need a modifier",
                                Some("Hold Ctrl, Shift, Alt or the command key with it, so typing still types.".to_owned()),
                                cx,
                            );
                        } else if let Some(other) =
                            crate::ui::in_app_keys::conflict(&s.layout.in_app_keybinds, id, &recorded)
                        {
                            kit::ui::toast_error(
                                "That key is taken",
                                Some(format!("{other} already uses it.")),
                                cx,
                            );
                        } else {
                            s.set_in_app_keybind(id, Some(recorded), cx);
                        }
                        cx.notify();
                        return true;
                    }
                    handle_recorder_key(s, Key::recorded(&ev.keystroke), true, cx)
                });
                if captured {
                    cx.stop_propagation();
                    return;
                }

                // Window shortcuts, as settings binds them: each action in
                // turn, matching the keystroke it is bound to exactly.
                for def in crate::ui::in_app_keys::DEFS
                    .iter()
                    .filter(|def| def.family == crate::ui::in_app_keys::Family::Window)
                {
                    let hit = store_kd.update(cx, |s, _| {
                        crate::ui::in_app_keys::resolved_keys(&s.layout.in_app_keybinds, def.id)
                            .iter()
                            .any(|key| crate::ui::in_app_keys::matches(&ev.keystroke, key))
                    });
                    if !hit {
                        continue;
                    }
                    match def.id {
                        "quick_switcher" => {
                            store_kd.update(cx, |s, cx| {
                                s.switcher_selected_idx = 0;
                                s.dispatch(Action::ToggleSwitcher, cx);
                                // Opening puts the caret in the search, so typing
                                // starts without a click; closing needs nothing.
                                if s.app.state.switcher.is_some() {
                                    let fh = s.switcher_input.read(cx).focus_handle.clone();
                                    window.focus(&fh, cx);
                                }
                            });
                        }
                        "toggle_sidebar" => {
                            store_kd.update(cx, |s, cx| {
                                s.toggle_sidebar(window, cx);
                            });
                        }
                        "open_settings" => {
                            store_kd.update(cx, |s, cx| {
                                if s.settings_open {
                                    s.settings_open = false;
                                    cx.notify();
                                } else {
                                    let sec = s.active_settings;
                                    s.open_settings(sec, cx);
                                }
                            });
                        }
                        "toggle_inbox" => {
                            store_kd.update(cx, |s, cx| {
                                s.toggle_inbox(cx);
                            });
                        }
                        "zoom_in" => {
                            store_kd.update(cx, |s, cx| s.zoom_step(10.0, window, cx));
                        }
                        "zoom_out" => {
                            store_kd.update(cx, |s, cx| s.zoom_step(-10.0, window, cx));
                        }
                        "zoom_reset" => {
                            store_kd.update(cx, |s, cx| s.zoom_reset(window, cx));
                        }
                        "search_messages" => {
                            store_kd.update(cx, |s, cx| {
                                let fh = s.search_input.read(cx).focus_handle.clone();
                                window.focus(&fh, cx);
                            });
                        }
                        _ => {}
                    }
                    cx.stop_propagation();
                    return;
                }

                if ev.keystroke.key == "escape" {
                    let handled = store_kd.update(cx, |s, cx| {
                        if s.video_popout_open {
                            s.set_video_popout(false, cx);
                            true
                        } else if s.activities_modal_open {
                            s.activities_modal_open = false;
                            cx.notify();
                            true
                        } else if s.share_menu_anchor.is_some() {
                            s.share_menu_anchor = None;
                            cx.notify();
                            true
                        } else if s.call_link_anchor.is_some() {
                            s.call_link_anchor = None;
                            cx.notify();
                            true
                        } else if s.volume_popover_target.is_some() {
                            s.volume_popover_target = None;
                            cx.notify();
                            true
                        } else if s.theme_popover_open {
                            s.theme_popover_open = false;
                            cx.notify();
                            true
                        } else if s.security_modal_open {
                            s.security_modal_open = false;
                            cx.notify();
                            true
                        } else if s.room_details_open.is_some() {
                            s.room_details_open = None;
                            cx.notify();
                            true
                        } else if s.emoji_picker.is_some() {
                            s.emoji_picker = None;
                            cx.notify();
                            true
                        } else if s.inbox_open {
                            s.inbox_open = false;
                            cx.notify();
                            true
                        } else if s.events_page_showing()
                            && s.event_form.is_none()
                            && s.event_to_cancel.is_none()
                        {
                            s.close_events_page(cx);
                            true
                        } else if s.add_people_open {
                            s.add_people_open = false;
                            cx.notify();
                            true
                        } else if s.invite_dialog_room.is_some() {
                            s.invite_dialog_room = None;
                            cx.notify();
                            true
                        } else if s.channel_overview_room.is_some() {
                            s.channel_overview_room = None;
                            s.channel_category_selected = None;
                            cx.notify();
                            true
                        } else if s.pins_open {
                            s.pins_open = false;
                            cx.notify();
                            true
                        } else if right_panels::inspector_overlay_open(
                            s,
                            resolve_viewport(window, cx).width_px,
                        ) {
                            right_panels::close_inspector(s);
                            cx.notify();
                            true
                        } else if s.mobile_drawer_open {
                            s.mobile_drawer_open = false;
                            cx.notify();
                            true
                        } else if s.settings_nav_open {
                            s.settings_nav_open = false;
                            cx.notify();
                            true
                        } else if s.settings_open {
                            s.settings_open = false;
                            s.recording_ptt = false;
                            s.recording_keybind_id = None;
                            s.recording_in_app_key = None;
                            cx.notify();
                            true
                        } else if s.app.state.switcher.is_some() {
                            s.dispatch(Action::CloseSwitcher, cx);
                            true
                        } else if s.call_fullscreen {
                            s.call_fullscreen = false;
                            cx.notify();
                            true
                        } else if escape_reaches_conversation(s) {
                            // Nothing is open over the conversation: Escape
                            // drops an edit or a reply first, then closes it on desktop.
                            // On Android, the system Back gesture maps to Escape:
                            // move the task to back (keeping the Activity alive for
                            // clean resume) instead of stranding the user or destroying
                            // NativeActivity.
                            if s.app.state.edit().is_some() {
                                s.dispatch(Action::CancelEdit, cx);
                                true
                            } else if s.app.state.compose().is_some() {
                                s.dispatch(Action::CancelCompose, cx);
                                true
                            } else if cfg!(not(target_os = "android")) {
                                s.dispatch(Action::CloseConversation, cx);
                                true
                            } else {
                                if !crate::platform_hooks::ime_active() {
                                    crate::platform_hooks::move_task_to_back();
                                }
                                true
                            }
                        } else if cfg!(any(target_os = "android", target_os = "ios")) {
                            if !crate::platform_hooks::ime_active() {
                                crate::platform_hooks::move_task_to_back();
                            }
                            true
                        } else {
                            false
                        }
                    });
                    if handled {
                        cx.stop_propagation();
                    }
                }
            })
            .on_modifiers_changed(move |ev: &ModifiersChangedEvent, _, cx| {
                let changes = keybinds::gpui_modifier_keys(&ev.modifiers);
                keybinds::handle_gpui_modifiers(&changes);
                let none_held = !ev.modifiers.modified();
                store_mc.update(cx, |s, cx| {
                    handle_recorder_modifiers(s, changes, none_held, cx);
                });
            })
            .on_key_up(move |ev: &KeyUpEvent, _, cx| {
                keybinds::handle_gpui_key(&ev.keystroke, false);
                let _ = store_ku.update(cx, |s, cx| {
                    handle_recorder_key(s, Key::recorded(&ev.keystroke), false, cx)
                });
            })
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                // A click on nothing takes the focus off a field, and leaves
                // it with the window so its shortcuts go on working.
                if !window.default_prevented() {
                    window.focus(&root_focus, cx);
                }
            })
            .child(shell)
            .when_some(compact_drawer_portal, |d, portal| d.child(portal))
            .child(inbox::render_inbox_popout(&self.store, window, cx))
            .child(dialogs::render_dialogs(&self.store, window, cx))
            .child(dialogs::render_video_popout(&self.store, window, cx))
            .child(activities::render_activities_modal(&self.store, window, cx))
            .child(settings::render_settings_modal(&self.store, window, cx))
            .child(call_stage::render_stream_pip(&self.store, window, cx))
            .child(call_stage::render_incoming_call_banner(&self.store, cx))
            .child(call_stage::render_fullscreen_call_portal(&self.store, window, cx))
            .child(Toaster::new());

        let pending_pics = self.store.read(cx).images.take_pending();
        if !pending_pics.is_empty() {
            let st_pics = self.store.clone();
            cx.defer(move |app| {
                let _ = st_pics.update(app, |s, cx| s.flush_pending_pictures(pending_pics, cx));
            });
        }

        // Linux compositors that refuse server-side decorations (GNOME/mutter
        // on stock Ubuntu) give the window no frame: nothing supplies edge
        // resizing, since gpui leaves hit-testing to the app. Where that
        // happens — and only there — the shell gets a thin grab frame whose
        // presses start an interactive resize and whose zones show the resize
        // cursor, the pattern gpui's window_shadow example blesses. Edges the
        // compositor tiles carry no grab padding, server-decorated windows
        // (X11, KDE) get their frame from the compositor and skip this, and
        // maximized windows cannot resize. Unlike the example, a press that
        // hits no edge does nothing here: the frame is for resizing, while
        // dragging belongs to the window bar.
        {
            if let gpui::Decorations::Client { tiling } = window.window_decorations() {
                if !window.is_maximized() {
                    return div()
                        .id("linux-resize-frame")
                        .size_full()
                        .bg(palette.rail)
                        .child(
                            gpui::canvas(
                                |_bounds, window, _cx| {
                                    window.insert_hitbox(
                                        gpui::Bounds::new(
                                            point(px(0.0), px(0.0)),
                                            window.window_bounds().get_bounds().size,
                                        ),
                                        gpui::HitboxBehavior::Normal,
                                    )
                                },
                                move |_bounds, hitbox, window, _cx| {
                                    let mouse = window.mouse_position();
                                    let size = window.window_bounds().get_bounds().size;
                                    let Some(edge) =
                                        resize_edge_at(mouse, px(RESIZE_GRAB_PX), size)
                                    else {
                                        return;
                                    };
                                    window.set_cursor_style(
                                        match edge {
                                            gpui::ResizeEdge::Top | gpui::ResizeEdge::Bottom => {
                                                gpui::CursorStyle::ResizeUpDown
                                            }
                                            gpui::ResizeEdge::Left
                                            | gpui::ResizeEdge::Right => {
                                                gpui::CursorStyle::ResizeLeftRight
                                            }
                                            gpui::ResizeEdge::TopLeft
                                            | gpui::ResizeEdge::BottomRight => {
                                                gpui::CursorStyle::ResizeUpLeftDownRight
                                            }
                                            gpui::ResizeEdge::TopRight
                                            | gpui::ResizeEdge::BottomLeft => {
                                                gpui::CursorStyle::ResizeUpRightDownLeft
                                            }
                                        },
                                        &hitbox,
                                    );
                                },
                            )
                            .size_full()
                            .absolute(),
                        )
                        .when(!tiling.top, |d| d.pt(px(RESIZE_GRAB_PX)))
                        .when(!tiling.bottom, |d| d.pb(px(RESIZE_GRAB_PX)))
                        .when(!tiling.left, |d| d.pl(px(RESIZE_GRAB_PX)))
                        .when(!tiling.right, |d| d.pr(px(RESIZE_GRAB_PX)))
                        .on_mouse_move(|_e, window, _cx| window.refresh())
                        .on_mouse_down(MouseButton::Left, move |ev, window, _cx| {
                            let size = window.window_bounds().get_bounds().size;
                            if let Some(edge) =
                                resize_edge_at(ev.position, px(RESIZE_GRAB_PX), size)
                            {
                                window.start_window_resize(edge);
                            }
                        })
                        .child(root_el)
                        .into_any_element();
                }
            }
        }

        root_el.into_any_element()
    }
}
