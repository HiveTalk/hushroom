//! Hushroom's icon in the system tray, which keeps Hushroom running with its window
//! closed: a StatusNotifierItem on Linux, on the session bus Hushroom is given,
//! and a notification-area icon on Windows. Clicking it opens the window; its
//! menu opens Hushroom, leaves a call and quits.

use std::{cell::Cell, sync::Arc};

/// Callback invoked when a tray menu item or click chooses an action.
pub type ChosenCallback = Arc<dyn Fn(Choice) + Send + Sync>;

/// The xdg-activation token of the tray click or Open Hushroom that is
/// opening the window, which lets a Wayland window come to the front.
#[cfg(target_os = "linux")]
static TOKEN: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// The token of the tray click that asked for the window, once.
#[allow(dead_code)]
pub fn take_activation_token() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        TOKEN
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// What the tray asks for, or says.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Open,
    Disconnect,
    Quit,
    /// A tray came or went, which decides what closing the window does.
    Available,
}

/// What the icon and its menu show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    /// A mention or a DM waits unread: the icon has a dot.
    pub unread: bool,
    /// In a call: the menu offers Disconnect.
    pub call: bool,
}

pub struct Tray {
    platform: platform::Tray,
    shown: Cell<Shown>,
}

impl Tray {
    /// Puts Hushroom's icon in the tray. `chosen` runs with what the person picked.
    /// Returns `None` where there's no tray to use.
    pub fn start(chosen: impl Fn(Choice) + Send + Sync + 'static) -> Option<Self> {
        let chosen: ChosenCallback = Arc::new(chosen);
        let platform = platform::Tray::start(chosen)?;
        Some(Self {
            platform,
            shown: Cell::new(Shown::default()),
        })
    }

    /// Whether a tray shows the icon now, so the window can close into it.
    #[allow(dead_code)]
    pub fn available(&self) -> bool {
        self.platform.available()
    }

    /// Shows the unread dot and the call's Disconnect, telling the tray only
    /// when they change.
    pub fn show(&self, shown: Shown) {
        if self.shown.replace(shown) != shown {
            self.platform.show(shown);
        }
    }
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RgbaPixel {
    r: u8,
    g: u8,
    b: u8,
    a: u8,
}

#[allow(dead_code)]
struct LogoPixels {
    width: u32,
    height: u32,
    pixels: Vec<RgbaPixel>,
}

#[allow(dead_code)]
impl LogoPixels {
    fn width(&self) -> u32 {
        self.width
    }

    fn height(&self) -> u32 {
        self.height
    }

    fn as_slice(&self) -> &[RgbaPixel] {
        &self.pixels
    }
}

#[allow(dead_code)]
fn in_circle(vx: f32, vy: f32, cx: f32, cy: f32, r: f32) -> bool {
    let dx = vx - cx;
    let dy = vy - cy;
    dx * dx + dy * dy <= r * r
}

/// Hushroom's mushroom, `ui/icons/logo.svg` drawn white on clear at
/// `MARK_SIDE` pixels square. Only its alpha is read.
#[allow(dead_code)]
const MARK_PNG: &[u8] = include_bytes!("../ui/icons/logo-256.png");
#[allow(dead_code)]
const MARK_SIDE: usize = 256;

/// How much of each of the mark's pixels the mushroom covers, row by row.
#[allow(dead_code)]
fn mark() -> Option<&'static [u8]> {
    static MARK: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();
    MARK.get_or_init(|| {
        let picture = image::load_from_memory_with_format(MARK_PNG, image::ImageFormat::Png)
            .ok()?
            .into_rgba8();
        (picture.width() as usize == MARK_SIDE && picture.height() as usize == MARK_SIDE)
            .then(|| picture.pixels().map(|pixel| pixel.0[3]).collect())
    })
    .as_deref()
}

/// The mushroom's share, from 0 to 1, of the box from `(x0, y0)` to
/// `(x1, y1)`, where 0 and 1 are the mark's edges.
#[allow(dead_code)]
fn mark_coverage(mark: &[u8], x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
    let span = |from: f32, to: f32| {
        let first = ((from * MARK_SIDE as f32) as usize).min(MARK_SIDE - 1);
        let last = ((to * MARK_SIDE as f32).ceil() as usize).clamp(first + 1, MARK_SIDE);
        first..last
    };
    let (columns, rows) = (span(x0, x1), span(y0, y1));
    let count = (columns.len() * rows.len()) as f32;
    let sum: u32 = rows
        .flat_map(|row| columns.clone().map(move |column| row * MARK_SIDE + column))
        .map(|index| u32::from(mark[index]))
        .sum();
    sum as f32 / (count * 255.0)
}

/// Hushroom's mushroom in violet (`#8b5cf6`), `size` pixels square, with a
/// red dot (`#f0545e`) for unread messages cut into its corner.
#[allow(dead_code)]
fn logo(size: u32, unread: bool) -> Option<LogoPixels> {
    if size == 0 {
        return None;
    }
    let mark = mark()?;
    const SUB: usize = 4;
    let inv = 1.0 / (SUB * SUB) as f32;
    let step = 1.0 / (size as f32 * SUB as f32);
    let mut pixels = Vec::with_capacity((size * size) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut violet = 0.0f32;
            let mut red = 0.0f32;
            for sy in 0..SUB {
                let top = (y as usize * SUB + sy) as f32 * step;
                let vy = (top + step / 2.0) * 108.0;
                for sx in 0..SUB {
                    let left = (x as usize * SUB + sx) as f32 * step;
                    let vx = (left + step / 2.0) * 108.0;
                    if unread && in_circle(vx, vy, 82.0, 82.0, 16.0) {
                        red += 1.0;
                    } else if !(unread && in_circle(vx, vy, 82.0, 82.0, 22.0)) {
                        violet += mark_coverage(mark, left, top, left + step, top + step);
                    }
                }
            }
            let total = violet + red;
            if total <= 0.0 {
                pixels.push(RgbaPixel {
                    r: 0,
                    g: 0,
                    b: 0,
                    a: 0,
                });
            } else {
                let r = ((0x8b as f32 * violet + 0xf0 as f32 * red) / total).round() as u8;
                let g = ((0x5c as f32 * violet + 0x54 as f32 * red) / total).round() as u8;
                let b = ((0xf6 as f32 * violet + 0x5e as f32 * red) / total).round() as u8;
                let a = (total * inv * 255.0).round().min(255.0) as u8;
                pixels.push(RgbaPixel { r, g, b, a });
            }
        }
    }
    Some(LogoPixels {
        width: size,
        height: size,
        pixels,
    })
}

#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(not(any(target_os = "linux", windows)))]
use none as platform;
#[cfg(windows)]
use windows as platform;

#[cfg(target_os = "linux")]
mod linux {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    };

    use ksni::{MenuItem, menu::StandardItem};

    use super::{Choice, ChosenCallback, Shown};

    /// The tray's sizes of the icon; the tray scales the nearest.
    const SIZES: [u32; 2] = [32, 64];

    pub struct Tray {
        updates: mpsc::Sender<Shown>,
        /// Registered with a running StatusNotifierWatcher.
        online: Arc<AtomicBool>,
    }

    impl Tray {
        pub fn start(chosen: ChosenCallback) -> Option<Self> {
            let icons = |unread| {
                SIZES
                    .iter()
                    .filter_map(|&size| super::logo(size, unread))
                    .map(|pixels| ksni::Icon {
                        width: pixels.width() as i32,
                        height: pixels.height() as i32,
                        // ARGB, in network byte order.
                        data: pixels
                            .as_slice()
                            .iter()
                            .flat_map(|pixel| [pixel.a, pixel.r, pixel.g, pixel.b])
                            .collect(),
                    })
                    .collect()
            };
            let online = Arc::new(AtomicBool::new(false));
            let item = Item {
                shown: Shown::default(),
                icons: [icons(false), icons(true)],
                chosen,
                online: online.clone(),
            };
            let (updates, shown) = mpsc::channel();
            // Registering waits on the bus, and so does each update.
            let started = std::thread::Builder::new()
                .name("hushroom-tray".into())
                .spawn(move || run(item, shown));
            if let Err(error) = started {
                tracing::warn!(%error, "could not start the tray icon");
                return None;
            }
            Some(Self { updates, online })
        }

        pub fn available(&self) -> bool {
            self.online.load(Ordering::Relaxed)
        }

        pub fn show(&self, shown: Shown) {
            let _ = self.updates.send(shown);
        }
    }

    fn run(item: Item, shown: mpsc::Receiver<Shown>) {
        use ksni::blocking::TrayMethods;
        let online = item.online.clone();
        let chosen = item.chosen.clone();
        online.store(true, Ordering::Relaxed);
        let handle = match item.assume_sni_available(true).spawn() {
            Ok(handle) => handle,
            Err(error) => {
                online.store(false, Ordering::Relaxed);
                tracing::info!(%error, "no tray icon; closing the window quits Hushroom");
                return;
            }
        };
        if online.load(Ordering::Relaxed) {
            tracing::info!("tray icon shown");
            choose(&chosen, Choice::Available);
        }
        for shown in shown {
            handle.update(|item| item.shown = shown);
        }
        handle.shutdown().wait();
    }

    struct Item {
        shown: Shown,
        /// The icon without the unread dot, and with it.
        icons: [Vec<ksni::Icon>; 2],
        chosen: ChosenCallback,
        online: Arc<AtomicBool>,
    }

    fn choose(chosen: &ChosenCallback, choice: Choice) {
        if choice == Choice::Open {
            *super::TOKEN
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                ksni::current_xdg_activation_token();
        }
        (chosen)(choice);
    }

    impl ksni::Tray for Item {
        fn id(&self) -> String {
            "hushroom".into()
        }

        fn title(&self) -> String {
            "Hushroom".into()
        }

        fn category(&self) -> ksni::Category {
            ksni::Category::Communications
        }

        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            self.icons[usize::from(self.shown.unread)].clone()
        }

        fn tool_tip(&self) -> ksni::ToolTip {
            ksni::ToolTip {
                title: "Hushroom".into(),
                description: if self.shown.unread {
                    "Unread messages".into()
                } else {
                    String::new()
                },
                ..Default::default()
            }
        }

        fn activate(&mut self, _x: i32, _y: i32) {
            choose(&self.chosen, Choice::Open);
        }

        fn menu(&self) -> Vec<MenuItem<Self>> {
            let item = |label: &str, choice| {
                StandardItem {
                    label: label.into(),
                    activate: Box::new(move |item: &mut Self| choose(&item.chosen, choice)),
                    ..Default::default()
                }
                .into()
            };
            let mut menu = vec![item("Open Hushroom", Choice::Open)];
            if self.shown.call {
                menu.push(item("Disconnect", Choice::Disconnect));
            }
            menu.push(MenuItem::Separator);
            menu.push(item("Quit", Choice::Quit));
            menu
        }

        fn watcher_online(&self) {
            tracing::info!("tray icon shown");
            self.online.store(true, Ordering::Relaxed);
            choose(&self.chosen, Choice::Available);
        }

        fn watcher_offline(&self, reason: ksni::OfflineReason) -> bool {
            tracing::info!(?reason, "no tray to show the icon");
            self.online.store(false, Ordering::Relaxed);
            choose(&self.chosen, Choice::Available);
            true
        }
    }
}

#[cfg(windows)]
mod windows {
    use std::cell::{Cell, RefCell};

    use windows_sys::{
        Win32::{
            Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
            System::LibraryLoader::GetModuleHandleW,
            UI::{
                Shell::{
                    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
                    NOTIFY_ICON_MESSAGE, NOTIFYICONDATAW, Shell_NotifyIconW,
                },
                WindowsAndMessaging::{
                    AppendMenuW, CreateIcon, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
                    DestroyIcon, DestroyMenu, DestroyWindow, GetCursorPos, GetSystemMetrics, HICON,
                    MF_SEPARATOR, MF_STRING, PostMessageW, RegisterClassW, RegisterWindowMessageW,
                    SM_CXSMICON, SetForegroundWindow, SetMenuDefaultItem, TPM_NONOTIFY,
                    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_APP, WM_CONTEXTMENU,
                    WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WM_USER, WNDCLASSW, WS_OVERLAPPED,
                },
            },
        },
        w,
    };

    use super::{Choice, ChosenCallback, Shown};

    /// The message the icon sends the hidden window with what happened to it.
    const ICON_MESSAGE: u32 = WM_APP + 1;
    /// Keyboard selection, which the shell sends as `NIN_SELECT` and `NIN_KEYSELECT`.
    const NIN_SELECT: u32 = WM_USER;
    const NIN_KEYSELECT: u32 = WM_USER + 1;
    const OPEN: usize = 1;
    const DISCONNECT: usize = 2;
    const QUIT: usize = 3;

    thread_local! {
        static ICON: RefCell<Option<Icon>> = const { RefCell::new(None) };
        static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    }

    struct Icon {
        data: NOTIFYICONDATAW,
        /// The notification area shows it.
        added: bool,
        /// Without the unread dot, and with it.
        icons: [HICON; 2],
        shown: Shown,
        chosen: ChosenCallback,
    }

    pub struct Tray {
        window: HWND,
    }

    impl Tray {
        pub fn start(chosen: ChosenCallback) -> Option<Self> {
            // SAFETY: plain Win32 calls on the UI thread; every pointer passed
            // lives across the call, and the window and icons are released in
            // `drop`.
            unsafe {
                let instance = GetModuleHandleW(std::ptr::null());
                let class = WNDCLASSW {
                    lpfnWndProc: Some(procedure),
                    hInstance: instance,
                    lpszClassName: w!("HushroomTray"),
                    ..std::mem::zeroed()
                };
                RegisterClassW(&class);
                // A hidden top-level window rather than a message-only one,
                // which wouldn't hear that Explorer restarted.
                let window = CreateWindowExW(
                    0,
                    w!("HushroomTray"),
                    w!("Hushroom"),
                    WS_OVERLAPPED,
                    0,
                    0,
                    0,
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    instance,
                    std::ptr::null(),
                );
                if window.is_null() {
                    tracing::warn!("could not make the tray icon's window");
                    return None;
                }
                TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
                let size = GetSystemMetrics(SM_CXSMICON).clamp(16, 256) as u32;
                let icons = [icon(size, false), icon(size, true)];
                let mut data = NOTIFYICONDATAW {
                    cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: window,
                    uID: 1,
                    uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
                    uCallbackMessage: ICON_MESSAGE,
                    hIcon: icons[0],
                    ..std::mem::zeroed()
                };
                for (place, unit) in data.szTip.iter_mut().zip("Hushroom".encode_utf16()) {
                    *place = unit;
                }
                let added = notify(NIM_ADD, &data);
                if !added {
                    tracing::info!("no notification area; closing the window quits Hushroom");
                }
                ICON.set(Some(Icon {
                    data,
                    added,
                    icons,
                    shown: Shown::default(),
                    chosen,
                }));
                Some(Self { window })
            }
        }

        pub fn available(&self) -> bool {
            ICON.with_borrow(|icon| icon.as_ref().is_some_and(|icon| icon.added))
        }

        pub fn show(&self, shown: Shown) {
            let data = ICON.with_borrow_mut(|icon| {
                let icon = icon.as_mut()?;
                icon.shown = shown;
                icon.data.hIcon = icon.icons[usize::from(shown.unread)];
                Some(icon.data)
            });
            if let Some(data) = data {
                notify(NIM_MODIFY, &data);
            }
        }
    }

    impl Drop for Tray {
        fn drop(&mut self) {
            if let Some(icon) = ICON.take() {
                notify(NIM_DELETE, &icon.data);
                for picture in icon.icons {
                    // SAFETY: the pictures are this tray's, and no longer shown.
                    unsafe { DestroyIcon(picture) };
                }
            }
            // SAFETY: the window is this tray's, on this thread.
            unsafe { DestroyWindow(self.window) };
        }
    }

    fn notify(message: NOTIFY_ICON_MESSAGE, data: &NOTIFYICONDATAW) -> bool {
        // SAFETY: the data names this tray's live window and icon.
        unsafe { Shell_NotifyIconW(message, data) != 0 }
    }

    /// The logo as an icon with an alpha channel: colour as BGRA, and an empty
    /// mask, which the alpha replaces.
    fn icon(size: u32, unread: bool) -> HICON {
        let Some(pixels) = super::logo(size, unread) else {
            return std::ptr::null_mut();
        };
        let colour: Vec<u8> = pixels
            .as_slice()
            .iter()
            .flat_map(|pixel| [pixel.b, pixel.g, pixel.r, pixel.a])
            .collect();
        // Rows of the 1-bit mask are padded to 16 bits.
        let mask = vec![0u8; size.div_ceil(16) as usize * 2 * size as usize];
        // SAFETY: both buffers hold `size` rows of `size` pixels.
        unsafe {
            CreateIcon(
                GetModuleHandleW(std::ptr::null()),
                size as i32,
                size as i32,
                1,
                32,
                mask.as_ptr(),
                colour.as_ptr(),
            )
        }
    }

    unsafe extern "system" fn procedure(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == ICON_MESSAGE {
            match lparam as u32 {
                WM_LBUTTONUP | NIN_SELECT | NIN_KEYSELECT => choose(Choice::Open),
                WM_RBUTTONUP | WM_CONTEXTMENU => menu(window),
                _ => {}
            }
            return 0;
        }
        // Explorer started again, with an empty notification area.
        if message == TASKBAR_CREATED.get() && message != 0 {
            if let Some(data) = ICON.with_borrow(|icon| icon.as_ref().map(|icon| icon.data)) {
                let added = notify(NIM_ADD, &data);
                ICON.with_borrow_mut(|icon| {
                    if let Some(icon) = icon {
                        icon.added = added;
                    }
                });
            }
            choose(Choice::Available);
            return 0;
        }
        // SAFETY: the default for every other message.
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    fn choose(choice: Choice) {
        if let Some(chosen) = ICON.with_borrow(|icon| icon.as_ref().map(|icon| icon.chosen.clone()))
        {
            chosen(choice);
        }
    }

    /// The icon's menu, at the pointer.
    fn menu(window: HWND) {
        let call = ICON.with_borrow(|icon| icon.as_ref().is_some_and(|icon| icon.shown.call));
        // SAFETY: the menu is made, shown and destroyed here, for a window of
        // this thread.
        let picked = unsafe {
            let menu = CreatePopupMenu();
            AppendMenuW(menu, MF_STRING, OPEN, w!("Open Hushroom"));
            if call {
                AppendMenuW(menu, MF_STRING, DISCONNECT, w!("Disconnect"));
            }
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            AppendMenuW(menu, MF_STRING, QUIT, w!("Quit"));
            SetMenuDefaultItem(menu, OPEN as u32, 0);
            let mut at = POINT { x: 0, y: 0 };
            GetCursorPos(&mut at);
            // Without this the menu stays open when clicking elsewhere.
            SetForegroundWindow(window);
            let picked = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                at.x,
                at.y,
                0,
                window,
                std::ptr::null(),
            );
            PostMessageW(window, WM_NULL, 0, 0);
            DestroyMenu(menu);
            picked as usize
        };
        match picked {
            OPEN => choose(Choice::Open),
            DISCONNECT => choose(Choice::Disconnect),
            QUIT => choose(Choice::Quit),
            _ => {}
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod none {
    use super::{ChosenCallback, Shown};

    pub struct Tray;

    impl Tray {
        pub fn start(_: ChosenCallback) -> Option<Self> {
            None
        }

        pub fn available(&self) -> bool {
            false
        }

        pub fn show(&self, _: Shown) {}
    }
}

#[cfg(test)]
mod tests {
    use super::RgbaPixel;

    #[test]
    fn the_logo_is_a_violet_mushroom_and_unread_adds_a_red_dot() {
        let plain = super::logo(32, false).unwrap();
        let unread = super::logo(32, true).unwrap();
        assert_eq!((plain.width(), plain.height()), (32, 32));
        let violet =
            |pixel: &RgbaPixel| pixel.a == 255 && (pixel.r, pixel.g, pixel.b) == (0x8b, 0x5c, 0xf6);
        let red =
            |pixel: &RgbaPixel| pixel.a == 255 && (pixel.r, pixel.g, pixel.b) == (0xf0, 0x54, 0x5e);
        assert!(plain.as_slice().iter().any(violet));
        assert!(!plain.as_slice().iter().any(red));
        assert!(unread.as_slice().iter().any(violet));
        // The dot is in the bottom-right corner.
        let corner = (24 * 32 + 24) as usize;
        assert!(red(&unread.as_slice()[corner]));
        // A mushroom: the cap spans the middle of the upper half, and the
        // corners above it and beside the stem are clear.
        let at = |x: usize, y: usize| plain.as_slice()[y * 32 + x];
        assert!((8..24).any(|x| violet(&at(x, 8))));
        assert_eq!(at(0, 0).a, 0);
        assert_eq!(at(31, 0).a, 0);
        assert_eq!(at(2, 29).a, 0);
        assert_eq!(at(29, 29).a, 0);
    }
}
