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
/// Linux window identity: the app id is how a Wayland compositor matches
/// the window to `org.hivetalk.Hushroom.desktop` for its dock and app-menu
/// icon, and the embedded PNG is for X11, where the icon rides on the window
/// itself. The desktop file and the PNG ship in the tar.gz and inside the
/// AppImage, but neither matters at runtime without these two.
#[cfg(all(feature = "desktop", target_os = "linux"))]
fn linux_window_identity(options: &mut WindowOptions) {
    use std::sync::OnceLock;
    static ICON: OnceLock<Option<Arc<image::RgbaImage>>> = OnceLock::new();
    let icon = ICON.get_or_init(|| {
        image::load_from_memory_with_format(
            include_bytes!("../packaging/linux/org.hivetalk.Hushroom.png"),
            image::ImageFormat::Png,
        )
        .ok()
        .map(|png| Arc::new(png.into_rgba8()))
    });
    options.app_id = Some("org.hivetalk.Hushroom".to_owned());
    options.icon = icon.clone();
}

#[cfg(all(feature = "desktop", not(target_os = "linux")))]
fn linux_window_identity(_: &mut WindowOptions) {}

/// Linux desktop integration, self-installed on startup: Wayland compositors
/// match the window's app id to `org.hivetalk.Hushroom.desktop` for the dock
/// icon, but the tar.gz ships no installer, so nothing ever placed that file
/// where the shell looks. Writes the desktop file (with Exec pointing at the
/// real binary, or the AppImage itself when running inside one) and the icons
/// into the user's XDG data dirs, only when missing or stale. Best-effort: a
/// read-only home or a missing dir must never block startup.
#[cfg(all(feature = "desktop", target_os = "linux"))]
fn install_linux_desktop_integration() {
    use std::path::Path;
    fn write_if_stale(path: &Path, content: &[u8]) {
        let stale = match std::fs::read(path) {
            Ok(existing) => existing != content,
            Err(_) => true,
        };
        if stale {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(path, content);
        }
    }

    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| !p.as_os_str().is_empty())
                .map(|home| home.join(".local/share"))
        });
    let Some(data_home) = data_home else { return };

    // The desktop entry spec quotes Exec paths holding spaces in double quotes.
    fn exec_quote(path: &Path) -> String {
        let s = path.to_string_lossy();
        if s.contains(' ') {
            format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
        } else {
            s.into_owned()
        }
    }
    let exe = std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .or_else(|| std::env::current_exe().ok());
    let Some(exe) = exe else { return };

    let template = include_str!("../packaging/linux/org.hivetalk.Hushroom.desktop");
    let exec_line = format!("Exec={} --open-link %u", exec_quote(&exe));
    let mut entry = String::with_capacity(template.len() + exe.as_os_str().len());
    for line in template.lines() {
        if line.starts_with("Exec=") {
            entry.push_str(&exec_line);
        } else {
            entry.push_str(line);
        }
        entry.push('\n');
    }

    write_if_stale(
        &data_home.join("applications/org.hivetalk.Hushroom.desktop"),
        entry.as_bytes(),
    );
    write_if_stale(
        &data_home.join("icons/hicolor/256x256/apps/org.hivetalk.Hushroom.png"),
        include_bytes!("../packaging/linux/org.hivetalk.Hushroom.png"),
    );
    write_if_stale(
        &data_home.join("icons/hicolor/scalable/apps/org.hivetalk.Hushroom.svg"),
        include_bytes!("../packaging/icon.svg"),
    );
}

#[cfg(all(feature = "desktop", target_os = "linux"))]
fn maybe_install_linux_desktop_integration() {
    std::thread::spawn(install_linux_desktop_integration);
}

#[cfg(all(feature = "desktop", not(target_os = "linux")))]
fn maybe_install_linux_desktop_integration() {}

#[cfg(feature = "cordn")]
mod keychain_wait;
pub mod in_app_keys;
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
    maybe_install_linux_desktop_integration();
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

    let app = application().with_assets(assets::asset_source());
    // macOS delivers `hushroom:` and web links through
    // `application:openURLs:`, never argv, on cold and warm starts both;
    // the store's external-intent drain picks the queue up.
    #[cfg(target_os = "macos")]
    app.on_open_urls(|urls| {
        tracing::info!("open_urls delivered: {urls:?}");
        for url in urls {
            crate::platform_hooks::push_pending_link(&url);
        }
    });
    app.run(move |cx| {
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

                let mut window_options = WindowOptions {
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
                };
                linux_window_identity(&mut window_options);
                open_root_window(
                    window_options,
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
                                                    s.pending_room_open
                                                        .as_deref()
                                                        .unwrap_or(""),
                                                );
                                                let dump_root = dbg_root.clone();
                                                let _ = std::fs::write(
                                                    dump_root.join("dbg_pend"),
                                                    body,
                                                );
                                            }
                                            other if other.starts_with("quick_mic ") => {
                                                match other["quick_mic ".len()..].trim() {
                                                    "open" => s.set_quick_mic_open(true, cx),
                                                    "close" => s.set_quick_mic_open(false, cx),
                                                    "arm" => s.arm_quick_mic_meter(cx),
                                                    _ => tracing::warn!(
                                                        "dbg_cmd: bad quick_mic arg"
                                                    ),
                                                }
                                            }
                                            other if other.starts_with("play_media ") => {
                                                let path = other["play_media ".len()..]
                                                    .trim()
                                                    .to_owned();
                                                if !path.is_empty() {
                                                    let media_log =
                                                        dbg_root.join("dbg_media.log");
                                                    std::thread::spawn(move || {
                                                        dbg_play_media(&path, &media_log)
                                                    });
                                                }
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
                                            "acct={} online={} busy={} notice={:?} rooms={} sel={:?} phase={:?} cam={:?} camode={:?} spk={} prev={} pend={}/{} qmic={} armed={} meter={}",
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
                                            usize::from(s.pending_room_open.is_some()),
                                            s.quick_mic_open,
                                            s.mic_meter_armed,
                                            s.input_meter.is_some(),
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

/// Debug-only: plays a local media file through the decoder and then the
/// whole player, as a room's video runs, to prove the platform backend
/// works; appends what it saw to `log`.
#[cfg(all(debug_assertions, feature = "mobile"))]
fn dbg_play_media(path: &str, log: &std::path::Path) {
    use std::io::Write as _;
    let mut out = std::fs::File::create(log).ok();
    let mut say = |line: String| {
        tracing::info!("play_media: {line}");
        if let Some(file) = out.as_mut() {
            let _ = writeln!(file, "{line}");
        }
    };
    let path_buf = std::path::PathBuf::from(path);
    let Ok(meta) = std::fs::metadata(&path_buf) else {
        say(format!("cannot stat {path}"));
        return;
    };
    say(format!("file: {} bytes", meta.len()));

    #[cfg(any(target_os = "macos", target_os = "android"))]
    let opened = hushroom_core::video::Video::open_path(&path_buf, true);
    #[cfg(not(any(target_os = "macos", target_os = "android")))]
    let opened = std::fs::read(&path_buf).ok().and_then(|bytes| {
        hushroom_core::video::Video::open(std::io::Cursor::new(bytes), true)
    });
    let Some(mut video) = opened else {
        say("decoder: open failed".to_owned());
        return;
    };
    say(format!(
        "decoder: opened {}x{} duration={:?} sound={:?}",
        video.width, video.height, video.duration_ms, video.sound
    ));

    let (mut pictures, mut sounds, mut audio_frames) = (0usize, 0usize, 0usize);
    let mut first_pts = None;
    let mut events = 0usize;
    let mut flat = 0usize;
    let mut checked_picture = false;
    loop {
        match video.decode() {
            Ok(hushroom_core::video::Next::Picture(time)) => {
                pictures += 1;
                first_pts = first_pts.or(time);
                if !checked_picture && video.width > 0 && video.height > 0 {
                    checked_picture = true;
                    let (width, height) = (video.width.min(160), video.height.min(160));
                    let mut rgba = vec![0u8; width as usize * height as usize * 4];
                    match video.picture(&mut rgba, width, height) {
                        Ok(()) => {
                            let distinct = rgba
                                .chunks_exact(4)
                                .step_by(397)
                                .map(|pixel| (pixel[0], pixel[1], pixel[2]))
                                .collect::<std::collections::BTreeSet<_>>()
                                .len();
                            if distinct <= 2 {
                                flat += 1;
                            }
                            say(format!(
                                "picture: {width}x{height} rgba distinct={distinct}"
                            ));
                        }
                        Err(error) => say(format!("picture() failed: {error:#}")),
                    }
                }
            }
            Ok(hushroom_core::video::Next::Sound(time)) => {
                sounds += 1;
                first_pts = first_pts.or(time);
                let sound = video.sound();
                let frames = if sound.channels > 0 {
                    sound.samples.len() / sound.channels
                } else {
                    0
                };
                audio_frames += frames;
                if sounds <= 2 {
                    let loud = sound
                        .samples
                        .iter()
                        .filter(|sample| sample.abs() > 0.0001)
                        .count();
                    say(format!(
                        "sound: {frames} frames @{}Hz x{} loud={loud}",
                        sound.rate, sound.channels
                    ));
                }
            }
            Ok(hushroom_core::video::Next::End) => break,
            Err(error) => {
                say(format!("decode error: {error:#}"));
                break;
            }
        }
        events += 1;
        if events >= 2_000 {
            say("decoder: event cap".to_owned());
            break;
        }
    }
    say(format!(
        "decoder: {pictures} pictures {sounds} sounds {audio_frames} audio frames first_pts={first_pts:?} flat={flat}"
    ));

    let seek_to = video.duration_ms.map_or(500, |duration| duration / 2);
    match video.seek(seek_to) {
        Ok(()) => {
            let mut after = 0usize;
            for _ in 0..40 {
                match video.decode() {
                    Ok(hushroom_core::video::Next::End) | Err(_) => break,
                    Ok(_) => after += 1,
                }
            }
            say(format!("seek({seek_to}): {after} events after"));
        }
        Err(error) => say(format!("seek({seek_to}) failed: {error:#}")),
    }
    drop(video);

    // The whole player: decoder, sound and frames, as a room's video runs.
    let frames = match hushroom_core::frames::Frames::create(320, 240) {
        Ok(frames) => frames,
        Err(error) => {
            say(format!("frames: {error:#}"));
            return;
        }
    };
    let Some(frames_path) = frames.path() else {
        say("frames: no path".to_owned());
        return;
    };
    let writer = match hushroom_core::frames::Writer::open(&frames_path) {
        Ok(writer) => writer,
        Err(error) => {
            say(format!("writer: {error:#}"));
            return;
        }
    };
    frames.unlink();
    let (controls_tx, controls_rx) =
        std::sync::mpsc::channel::<hushroom_core::video_player::Control>();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let reports = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let worker_reports = reports.clone();
    let worker_stop = stop.clone();
    let play_path = path_buf.clone();
    let play_size = meta.len();
    let player = std::thread::Builder::new()
        .name("dbg-play-media".into())
        .spawn(move || {
            let _ = controls_tx.send(hushroom_core::video_player::Control::Downloaded {
                size: Some(play_size),
            });
            let mut report = |report: hushroom_core::video_player::Report| {
                let line = match report {
                    hushroom_core::video_player::Report::Opened {
                        duration_ms,
                        width,
                        height,
                        sound,
                    } => {
                        format!("Opened {width}x{height} dur={duration_ms:?} sound={sound}")
                    }
                    hushroom_core::video_player::Report::Needs { at } => {
                        format!("Needs {at}")
                    }
                    hushroom_core::video_player::Report::Finished => "Finished".to_owned(),
                };
                worker_reports
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .push(line);
            };
            hushroom_core::video_player::play(
                hushroom_core::video_player::Playing {
                    path: play_path,
                    size: Some(play_size),
                    width: 320,
                    height: 240,
                    sound: true,
                    speakers: None,
                    volume: 1.0,
                },
                writer,
                controls_rx,
                &worker_stop,
                &mut report,
            )
        });
    let Ok(player) = player else {
        say("player: could not spawn".to_owned());
        return;
    };
    let mut shown = 0usize;
    let mut fresh = 0usize;
    let mut last = 0u64;
    for _ in 0..15 {
        std::thread::sleep(std::time::Duration::from_millis(200));
        fresh += usize::from(frames.has_fresh());
        if let Some(((_width, _height), time)) =
            frames.take_timed(|width, height, _pixels| (width, height))
        {
            if time != last {
                shown += 1;
                last = time;
            }
        }
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let result = player.join();
    say(format!(
        "player: {shown} distinct frames ({fresh} fresh polls), {}",
        match result {
            Ok(Ok(())) => "finished ok".to_owned(),
            Ok(Err(error)) => format!("error: {error:#}"),
            Err(_) => "panicked".to_owned(),
        }
    ));
    for line in reports
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
    {
        say(format!("report: {line}"));
    }
}
