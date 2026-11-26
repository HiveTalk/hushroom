//! Yapfast's icon in the system tray, which keeps Yapfast running with its window
//! closed: a StatusNotifierItem on Linux, on the session bus Yapfast is given,
//! and a notification-area icon on Windows. Clicking it opens the window; its
//! menu opens Yapfast, leaves a call and quits.

use std::{cell::Cell, sync::Arc};

/// Callback invoked when a tray menu item or click chooses an action.
pub type ChosenCallback = Arc<dyn Fn(Choice) + Send + Sync>;

/// The xdg-activation token of the tray click or Open Yapfast that is
/// opening the window, which lets a Wayland window come to the front.
#[cfg(target_os = "linux")]
static TOKEN: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// The token of the tray click that asked for the window, once.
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
    /// Puts Yapfast's icon in the tray. `chosen` runs with what the person picked.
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RgbaPixel {
    r: u8,
    g: u8,
    b: u8,
    a: u8,
}

struct LogoPixels {
    width: u32,
    height: u32,
    pixels: Vec<RgbaPixel>,
}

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

/// Exact vertices of Yapfast's burst polygon in `ui/icons/logo.svg` (`viewBox="12 12 78 78"`).
const BURST_POLY: [(f32, f32); 19] = [
    (50.0, 14.0),
    (58.0, 27.0),
    (73.0, 19.0),
    (72.0, 35.0),
    (88.0, 38.0),
    (77.0, 50.0),
    (87.0, 62.0),
    (71.0, 64.0),
    (69.0, 78.0),
    (56.0, 71.0),
    (38.0, 88.0),
    (40.0, 71.0),
    (26.0, 74.0),
    (30.0, 60.0),
    (14.0, 52.0),
    (27.0, 43.0),
    (18.0, 29.0),
    (35.0, 31.0),
    (37.0, 17.0),
];

fn point_in_polygon(px: f32, py: f32, poly: &[(f32, f32)]) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        let intersect = ((yi > py) != (yj > py))
            && (px < (xj - xi) * (py - yi) / (yj - yi) + xi);
        if intersect {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn dist_sq_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let dx = bx - ax;
    let dy = by - ay;
    let len_sq = dx * dx + dy * dy;
    if len_sq == 0.0 {
        return (px - ax) * (px - ax) + (py - ay) * (py - ay);
    }
    let t = (((px - ax) * dx + (py - ay) * dy) / len_sq).clamp(0.0, 1.0);
    let cx = ax + t * dx;
    let cy = ay + t * dy;
    (px - cx) * (px - cx) + (py - cy) * (py - cy)
}

fn in_burst_outline(vx: f32, vy: f32) -> bool {
    if point_in_polygon(vx, vy, &BURST_POLY) {
        return true;
    }
    // `stroke-width="3" stroke-linejoin="round"` => radius 1.5 around every edge.
    let r_sq = 1.5_f32 * 1.5_f32;
    for i in 0..BURST_POLY.len() {
        let (ax, ay) = BURST_POLY[i];
        let (bx, by) = BURST_POLY[(i + 1) % BURST_POLY.len()];
        if dist_sq_segment(vx, vy, ax, ay, bx, by) <= r_sq {
            return true;
        }
    }
    false
}

fn in_circle(vx: f32, vy: f32, cx: f32, cy: f32, r: f32) -> bool {
    let dx = vx - cx;
    let dy = vy - cy;
    dx * dx + dy * dy <= r * r
}

/// Yapfast's logo in Yap's marigold (`#ffbf47`), `size` pixels square, with a
/// red dot (`#f0545e`) for unread messages cut into its corner.
fn logo(size: u32, unread: bool) -> Option<LogoPixels> {
    if size == 0 {
        return None;
    }
    const SUB: usize = 4;
    let inv = 1.0 / (SUB * SUB) as f32;
    let mut pixels = Vec::with_capacity((size * size) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut marigold = 0usize;
            let mut red = 0usize;
            for sy in 0..SUB {
                let fy = y as f32 + (sy as f32 + 0.5) / SUB as f32;
                let vy = 12.0 + (fy / size as f32) * 78.0;
                for sx in 0..SUB {
                    let fx = x as f32 + (sx as f32 + 0.5) / SUB as f32;
                    let vx = 12.0 + (fx / size as f32) * 78.0;
                    if unread && in_circle(vx, vy, 74.0, 74.0, 15.0) {
                        red += 1;
                    } else if !(unread && in_circle(vx, vy, 74.0, 74.0, 21.0))
                        && in_burst_outline(vx, vy)
                        && !in_circle(vx, vy, 38.0, 51.0, 5.0)
                        && !in_circle(vx, vy, 51.0, 51.0, 5.0)
                        && !in_circle(vx, vy, 64.0, 51.0, 5.0)
                    {
                        marigold += 1;
                    }
                }
            }
            let total = marigold + red;
            if total == 0 {
                pixels.push(RgbaPixel {
                    r: 0,
                    g: 0,
                    b: 0,
                    a: 0,
                });
            } else {
                let mw = marigold as f32;
                let rw = red as f32;
                let denom = total as f32;
                let r = ((0xff as f32 * mw + 0xf0 as f32 * rw) / denom).round() as u8;
                let g = ((0xbf as f32 * mw + 0x54 as f32 * rw) / denom).round() as u8;
                let b = ((0x47 as f32 * mw + 0x5e as f32 * rw) / denom).round() as u8;
                let a = (total as f32 * inv * 255.0).round() as u8;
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
                .name("yapfast-tray".into())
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
                tracing::info!(%error, "no tray icon; closing the window quits Yapfast");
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
            "yapfast".into()
        }

        fn title(&self) -> String {
            "Umbra".into()
        }

        fn category(&self) -> ksni::Category {
            ksni::Category::Communications
        }

        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            self.icons[usize::from(self.shown.unread)].clone()
        }

        fn tool_tip(&self) -> ksni::ToolTip {
            ksni::ToolTip {
                title: "Umbra".into(),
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
            let mut menu = vec![item("Open Umbra", Choice::Open)];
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
                    lpszClassName: w!("UmbraTray"),
                    ..std::mem::zeroed()
                };
                RegisterClassW(&class);
                // A hidden top-level window rather than a message-only one,
                // which wouldn't hear that Explorer restarted.
                let window = CreateWindowExW(
                    0,
                    w!("UmbraTray"),
                    w!("Umbra"),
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
                for (place, unit) in data.szTip.iter_mut().zip("Umbra".encode_utf16()) {
                    *place = unit;
                }
                let added = notify(NIM_ADD, &data);
                if !added {
                    tracing::info!("no notification area; closing the window quits Umbra");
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
            AppendMenuW(menu, MF_STRING, OPEN, w!("Open Umbra"));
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
    use super::{Choice, ChosenCallback, Shown};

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
    fn the_logo_is_marigold_and_unread_adds_a_red_dot() {
        let plain = super::logo(32, false).unwrap();
        let unread = super::logo(32, true).unwrap();
        assert_eq!((plain.width(), plain.height()), (32, 32));
        let marigold =
            |pixel: &RgbaPixel| pixel.a == 255 && (pixel.r, pixel.g, pixel.b) == (0xff, 0xbf, 0x47);
        let red =
            |pixel: &RgbaPixel| pixel.a == 255 && (pixel.r, pixel.g, pixel.b) == (0xf0, 0x54, 0x5e);
        assert!(plain.as_slice().iter().any(marigold));
        assert!(!plain.as_slice().iter().any(red));
        assert!(unread.as_slice().iter().any(marigold));
        // The dot is in the bottom-right corner.
        let corner = (24 * 32 + 24) as usize;
        assert!(red(&unread.as_slice()[corner]));
    }
}
