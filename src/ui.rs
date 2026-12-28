//! GPUI + Anthos Handbook presentation layer driving `hushroom_core::application::Application`.

use std::{cell::Cell, path::PathBuf, rc::Rc, sync::Arc};

use kit::base::open_root_window;
use anyhow::Result;
use gpui::{AppContext, WindowOptions};
#[cfg(feature = "desktop")]
use gpui::{Bounds, Size, TitlebarOptions, WindowBounds, px};
#[cfg(feature = "desktop")]
use gpui_platform::application;
use hushroom_core::runtime::BackgroundRuntime;

#[cfg(feature = "desktop")]
use crate::graphics;

mod app_menu;
pub mod assets;
pub mod browser;
#[cfg(feature = "cordn")]
mod coordinator_icons;
pub mod cordn_theme;
pub mod emoji_catalog;
pub mod hushroom_theme;
pub mod image_view;
pub mod images;
pub mod kept;
#[cfg(feature = "cordn")]
mod keychain_wait;
pub mod layout_prefs;
pub mod store;
pub mod theme;
pub mod updates;
pub mod views;

#[cfg(test)]
mod tests;

/// How the desktop window ended.
#[allow(dead_code)]
pub enum Exit {
    Closed,
    UseSoftware(String),
    Restart,
    Update(crate::update::install::Prepared),
}

#[cfg(feature = "desktop")]
pub fn run(
    runtime: BackgroundRuntime,
    root: PathBuf,
    preview: bool,
    _renderer: Option<graphics::Renderer>,
    gpu_failure: Option<String>,
    background: bool,
    open_link: Option<String>,
) -> Result<Exit> {
    let mut layout = layout_prefs::Layout::read(&root);
    let instance = if preview {
        None
    } else {
        match crate::instance::claim(&root, !layout.multiple_windows, background, open_link.clone())
        {
            crate::instance::Start::Run(inst) => Some(inst),
            crate::instance::Start::Handed => return Ok(Exit::Closed),
        }
    };

    // The account's folder and database had Staircase's names up to 0.0.7.
    // They are renamed here, before anything opens them, and only by a start
    // that has the folder to itself; any other reads them where they are.
    #[cfg(feature = "cordn")]
    if instance.as_ref().is_some_and(|held| held.holds_folder()) {
        // Pins and collapsed categories belong to one account: a folder
        // from before accounts moves its legacy lists to its owner's
        // entry, never to whichever account signs in first. This runs
        // before the accounts are adopted, while the legacy folders still
        // say whose they are.
        if let Some(owner) = hushroom_core::cordn_chat::legacy_pubkey(&root)
            .and_then(|pk| hushroom_core::cordn::encode_npub(&pk))
        {
            let mut migrated = false;
            if !layout.pinned.is_empty() {
                let pins = std::mem::take(&mut layout.pinned);
                layout
                    .pinned_by_account
                    .entry(owner.clone())
                    .or_insert(pins);
                migrated = true;
            }
            if !layout.collapsed.is_empty() {
                let collapsed = std::mem::take(&mut layout.collapsed);
                layout
                    .collapsed_by_account
                    .entry(owner)
                    .or_insert(collapsed);
                migrated = true;
            }
            if migrated {
                layout.write(&root);
            }
        }
        let renamed = hushroom_core::cordn_chat::adopt_names(&root);
        if !renamed.is_empty() {
            tracing::info!(?renamed, "gave the account its names of 0.0.8");
        }
        if hushroom_core::cordn_chat::adopt_accounts(&root) {
            tracing::info!("gave each saved account its own folder");
        }
    }

    if gpu_failure.is_some() && layout.gpu_rendering {
        layout.gpu_rendering = false;
        layout.write(&root);
    }

    let runtime = Arc::new(runtime);
    let exit_reason = Rc::new(Cell::new(None::<Exit>));
    let exit_for_app = exit_reason.clone();
    let system_title_bar = layout.system_title_bar.unwrap_or(false);
    views::window_bar::set_native_chrome(system_title_bar);
    let placement = layout.window;

    // The viewer's larger copy of a zoomed photo is made ready to draw as
    // it is decoded, off the window's thread.
    hushroom_core::chat::set_shown_pixels(images::make_shown_pixels);

    application()
        .with_assets(assets::asset_source())
        .run(move |cx| {
            kit::base::init(cx);
            kit::text::ensure_input_keybindings(cx);
            app_menu::init(cx);
            assets::register_fonts(cx);
            theme::apply_layout_globals(&layout, cx);

            let width = placement.map_or(1360.0, |p| p.width.clamp(520.0, 2560.0));
            let height = placement.map_or(860.0, |p| p.height.clamp(480.0, 1600.0));
            let bounds = Bounds::centered(None, Size::new(px(width), px(height)), cx);

            let window_bounds = match placement {
                Some(p) if p.maximized => WindowBounds::Maximized(bounds),
                _ => WindowBounds::Windowed(bounds),
            };

            // The store looks for a saved account as it is made, so the
            // keychain is asked first. The preview opens no account.
            #[cfg(feature = "cordn")]
            let keychain_root = (!preview).then(|| root.clone());
            cx.spawn(async move |cx| {
                #[cfg(feature = "cordn")]
                let waiting = match keychain_root {
                    Some(root) => {
                        // Usually there is an answer long before this shows.
                        let notice =
                            keychain_wait::after(std::time::Duration::from_secs(2), cx);
                        crate::keychain::unlock(cx, &root).await;
                        Some(notice)
                    }
                    None => None,
                };
                let open_task = cx.update(|cx| {
                    let store = cx.new(|cx| {
                        store::HushroomStore::new(
                            runtime.clone(),
                            root.clone(),
                            preview,
                            layout.clone(),
                            instance,
                            gpu_failure,
                            open_link,
                            exit_for_app.clone(),
                            cx,
                        )
                    });

                    open_root_window(
                        WindowOptions {
                            window_bounds: Some(window_bounds),
                            window_min_size: Some(Size::new(px(480.0), px(460.0))),
                            titlebar: Some(TitlebarOptions {
                                title: Some("Hushroom — Sovereign Cordn & MLS Messenger".into()),
                                appears_transparent: !system_title_bar,
                                traffic_light_position: if cfg!(target_os = "macos") && !system_title_bar {
                                    Some(gpui::point(px(12.0), px(10.0)))
                                } else {
                                    None
                                },
                            }),
                            ..Default::default()
                        },
                        cx,
                        move |window, cx| {
                            let store_for_close = store.clone();
                            window.on_window_should_close(cx, move |_, cx| {
                                store_for_close.update(cx, |s, cx| s.close_stream_popout(cx));
                                cx.quit();
                                true
                            });
                            views::HushroomRootView::new(store.clone(), window, cx)
                        },
                    )
                });
                if let Err(error) = open_task.await {
                    tracing::error!(%error, "could not open GPUI Hushroom window");
                    cx.update(|cx| cx.quit());
                }
                #[cfg(feature = "cordn")]
                if let Some(notice) = waiting {
                    notice.close(cx);
                }
            })
            .detach();
        });

    Ok(exit_reason.take().unwrap_or(Exit::Closed))
}

#[cfg(feature = "mobile")]
pub fn run_with_platform(
    platform: Rc<dyn gpui::Platform>,
    runtime: BackgroundRuntime,
    root: PathBuf,
    open_link: Option<String>,
) -> Result<()> {
    let layout = layout_prefs::Layout::read(&root);
    let runtime = Arc::new(runtime);
    let exit_reason = Rc::new(Cell::new(None::<Exit>));
    let exit_for_app = exit_reason.clone();
    views::window_bar::set_native_chrome(false);

    hushroom_core::chat::set_shown_pixels(images::make_shown_pixels);

    gpui::Application::with_platform(platform)
        .with_assets(assets::asset_source())
        .run(move |cx| {
            kit::base::init(cx);
            kit::text::ensure_input_keybindings(cx);
            app_menu::init(cx);
            assets::register_fonts(cx);
            theme::apply_layout_globals(&layout, cx);

            #[cfg(feature = "cordn")]
            let keychain_root = root.clone();
            cx.spawn(async move |cx| {
                #[cfg(feature = "cordn")]
                let waiting = {
                    let notice = keychain_wait::after(std::time::Duration::from_secs(2), cx);
                    crate::keychain::unlock(cx, &keychain_root).await;
                    Some(notice)
                };
                let (open_task, store_dbg) = cx.update(|cx| {
                    let store = cx.new(|cx| {
                        store::HushroomStore::new(
                            runtime.clone(),
                            root.clone(),
                            false,
                            layout.clone(),
                            None,
                            None,
                            open_link,
                            exit_for_app.clone(),
                            cx,
                        )
                    });
                    let store_dbg = store.clone();

                    let open_task = open_root_window(WindowOptions::default(), cx, move |window, cx| {
                        let store_for_close = store.clone();
                        window.on_window_should_close(cx, move |_, cx| {
                            store_for_close.update(cx, |s, cx| s.close_stream_popout(cx));
                            cx.quit();
                            true
                        });
                        views::HushroomRootView::new(store.clone(), window, cx)
                    });
                    (open_task, store_dbg)
                });
                #[cfg(not(debug_assertions))]
                let _ = store_dbg;
                match open_task.await {
                    Ok(handle) => {
                        let (ime_tx, mut ime_rx) = tokio::sync::mpsc::unbounded_channel::<()>();
                        crate::platform_hooks::register_ime_refresh(Box::new(move || {
                            let _ = ime_tx.send(());
                        }));
                        cx.spawn(async move |cx| {
                            while ime_rx.recv().await.is_some() {
                                let _ = cx.update_window(handle.into(), |_, window, _| {
                                    window.refresh();
                                });
                            }
                        })
                        .detach();

                        #[cfg(debug_assertions)]
                        {
                            let dbg_root = root.clone();
                            let dbg_store = store_dbg.clone();
                            cx.spawn(async move |cx| {
                                cx.background_executor()
                                    .timer(std::time::Duration::from_secs(2))
                                    .await;
                                let mut ran: Option<String> = None;
                                loop {
                                    let dbg_read = dbg_root.clone();
                                    let script = cx
                                        .background_executor()
                                        .spawn(async move {
                                            std::fs::read_to_string(dbg_read.join("dbg_cmd")).ok()
                                        })
                                        .await;
                                    let Some(script) = script else {
                                        cx.background_executor()
                                            .timer(std::time::Duration::from_secs(1))
                                            .await;
                                        continue;
                                    };
                                    let script = script.trim().to_owned();
                                    if ran.as_deref() == Some(script.as_str()) {
                                        cx.background_executor()
                                            .timer(std::time::Duration::from_secs(1))
                                            .await;
                                        continue;
                                    }
                                    ran = Some(script.clone());
                                    for cmd in script.lines().map(str::trim).filter(|l| !l.is_empty()) {
                                        tracing::info!("dbg_cmd: {cmd}");
                                        let cmd = cmd.to_owned();
                                        let _ = dbg_store.update(cx, |s, cx| match cmd.as_str() {
                                            "settings_voice" => {
                                                s.open_settings(store::SettingsSection::Voice, cx)
                                            }
                                            "preview" => s.dispatch(
                                                hushroom_core::application::Action::Preview,
                                                cx,
                                            ),
                                            "logout" => s.dispatch(
                                                hushroom_core::application::Action::Logout,
                                                cx,
                                            ),
                                            "camera_test" => s.toggle_camera_test(cx),
                                            "open_first" => {
                                                if let Some(rid) = s
                                                    .app
                                                    .state
                                                    .rooms
                                                    .first()
                                                    .map(|r| r.id.clone())
                                                {
                                                    s.dispatch(
                                                        hushroom_core::application::Action::Open(
                                                            rid,
                                                        ),
                                                        cx,
                                                    );
                                                }
                                            }
                                            "join_voice" => {
                                                if let Some(rid) =
                                                    s.app.state.selected.clone()
                                                {
                                                    s.dispatch(
                                                        hushroom_core::application::Action::RequestJoinVoice(
                                                            rid,
                                                        ),
                                                        cx,
                                                    );
                                                }
                                            }
                                            "leave_voice" => s.dispatch(
                                                hushroom_core::application::Action::Voice(
                                                    hushroom_core::voice::Command::Leave,
                                                ),
                                                cx,
                                            ),
                                            "speaker" => s.toggle_speakerphone(cx),
                                            "call_audio_on" => {
                                                crate::platform_hooks::call_audio_set(true, false)
                                            }
                                            "call_audio_off" => {
                                                crate::platform_hooks::call_audio_set(false, false)
                                            }
                                            "speaker_raw" => {
                                                let on = !s.speaker_on;
                                                s.speaker_on =
                                                    crate::platform_hooks::call_audio_speakerphone(on);
                                                cx.notify();
                                            }
                                            "restore" => {
                                                let accounts_dir =
                                                    dbg_root.join("accounts");
                                                if let Ok(mut dirs) =
                                                    std::fs::read_dir(&accounts_dir)
                                                {
                                                    if let Some(Ok(entry)) = dirs.next() {
                                                        if let Some(pk) = entry.file_name()
                                                            .to_str()
                                                            .map(str::to_owned)
                                                        {
                                                            s.dispatch(
                                                                hushroom_core::application::Action::Restore(
                                                                    pk,
                                                                ),
                                                                cx,
                                                            );
                                                        }
                                                    }
                                                }
                                            }
                                            "push_room" => {
                                                // Exercises the same queue a
                                                // notification tap lands in.
                                                crate::platform_hooks::push_room_open(
                                                    "dbg-room",
                                                );
                                            }
                                            "push_link" => {
                                                crate::platform_hooks::push_pending_link(
                                                    "hushroom://dbg",
                                                );
                                            }
                                            "ks_probe" => {
                                                let result =
                                                    crate::platform_hooks::read_keystore();
                                                let text = match result {
                                                    Ok(Some(bytes)) => {
                                                        format!("ok len={}", bytes.len())
                                                    }
                                                    Ok(None) => "ok none".to_owned(),
                                                    Err(e) => format!("err {e}"),
                                                };
                                                let ks_root = dbg_root.clone();
                                                let _ = std::fs::write(
                                                    ks_root.join("dbg_ks"),
                                                    text,
                                                );
                                            }
                                            "dump_rooms" => {
                                                let body = s
                                                    .app
                                                    .state
                                                    .rooms
                                                    .iter()
                                                    .map(|r| format!("{} {}", r.id, r.name))
                                                    .collect::<Vec<_>>()
                                                    .join("\n");
                                                let dump_root = dbg_root.clone();
                                                let _ = std::fs::write(
                                                    dump_root.join("dbg_rooms"),
                                                    body,
                                                );
                                            }
                                            "dump_pend" => {
                                                let body = format!(
                                                    "links:\n{}\nrooms:\n{}",
                                                    s.pending_links
                                                        .iter()
                                                        .cloned()
                                                        .collect::<Vec<_>>()
                                                        .join("\n"),
                                                    s.pending_room_opens
                                                        .iter()
                                                        .cloned()
                                                        .collect::<Vec<_>>()
                                                        .join("\n"),
                                                );
                                                let dump_root = dbg_root.clone();
                                                let _ = std::fs::write(
                                                    dump_root.join("dbg_pend"),
                                                    body,
                                                );
                                            }
                                            other => {
                                                #[cfg(feature = "cordn")]
                                                if let Some(name) =
                                                    other.strip_prefix("create_group ")
                                                {
                                                    let name = name.trim();
                                                    if !name.is_empty() {
                                                        s.cordn_cmd(
                                                            hushroom_core::chat::CordnCommand::CreateGroup {
                                                                name: name.to_owned(),
                                                                description: String::new(),
                                                                coordinator: s
                                                                    .create_group_hosting(),
                                                                voice: false,
                                                                icon: Some("💬".to_owned()),
                                                                picture: None,
                                                                members: Vec::new(),
                                                                admins: Vec::new(),
                                                            },
                                                            cx,
                                                        );
                                                    }
                                                } else {
                                                    tracing::warn!("dbg_cmd: unknown {other}");
                                                }
                                                #[cfg(not(feature = "cordn"))]
                                                tracing::warn!("dbg_cmd: unknown {other}");
                                            }
                                        });
                                        cx.background_executor()
                                            .timer(std::time::Duration::from_millis(400))
                                            .await;
                                    }
                                    let diag_root = dbg_root.clone();
                                    let _ = dbg_store.update(cx, |s, _| {
                                        let diag = format!(
                                            "acct={} online={} busy={} notice={:?} rooms={} sel={:?} phase={:?} cam={:?} camode={:?} spk={} prev={} pend={}/{}",
                                            s.app.state.account.is_some(),
                                            s.app.state.online,
                                            s.app.state.busy,
                                            s.app.state.notice,
                                            s.app.state.rooms.len(),
                                            s.app.state.selected,
                                            s.app.state.voice.phase,
                                            s.app.state.voice.camera_phase,
                                            s.call_audio_mode,
                                            s.speaker_on,
                                            s.app.state.preview,
                                            s.pending_links.len(),
                                            s.pending_room_opens.len(),
                                        );
                                        let _ =
                                            std::fs::write(diag_root.join("dbg_state"), diag);
                                    });
                                    let dbg_write = dbg_root.clone();
                                    let _ = cx
                                        .background_executor()
                                        .spawn(async move {
                                            let _ = std::fs::write(
                                                dbg_write.join("dbg_result"),
                                                format!("{script}\n"),
                                            );
                                        })
                                        .await;
                                    cx.background_executor()
                                        .timer(std::time::Duration::from_secs(1))
                                        .await;
                                }
                            })
                            .detach();
                        }
                    }
                    Err(error) => {
                        tracing::error!(%error, "could not open GPUI Hushroom mobile window");
                        cx.update(|cx| cx.quit());
                    }
                }
                #[cfg(feature = "cordn")]
                if let Some(notice) = waiting {
                    notice.close(cx);
                }
            })
            .detach();
        });

    Ok(())
}
