//! Runtime platform hooks injected by mobile shells (such as `hushroom-android`)
//! so the shared GPUI UI crate never depends directly on `gpui-mobile` or JNI.

#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicBool, AtomicI32, AtomicI64, Ordering},
};

pub type OpenUrlFn = Box<dyn Fn(&str) -> anyhow::Result<()> + Send + Sync>;
pub type ShowNotificationFn = Box<dyn Fn(&str, &str, Option<&str>) + Send + Sync>;
pub type ReadKeystoreFn = Box<dyn Fn() -> anyhow::Result<Option<Vec<u8>>> + Send + Sync>;
pub type WriteKeystoreFn = Box<dyn Fn(&[u8]) -> anyhow::Result<()> + Send + Sync>;
pub type MoveTaskToBackFn = Box<dyn Fn() + Send + Sync>;
pub type ImeRefreshFn = Box<dyn Fn() + Send + Sync>;
/// `(in_call, camera_on)`: enters/leaves call audio mode and the
/// foreground service; `camera_on` adds the camera service type.
pub type CallAudioSetFn = Box<dyn Fn(bool, bool) + Send + Sync>;
/// Speakerphone on/off, returning the state that took effect.
pub type CallAudioSpeakerFn = Box<dyn Fn(bool) -> bool + Send + Sync>;
pub type CallAudioSpeakerOnFn = Box<dyn Fn() -> bool + Send + Sync>;

pub struct PlatformHooks {
    pub open_url: OpenUrlFn,
    pub show_notification: ShowNotificationFn,
    pub read_keystore: ReadKeystoreFn,
    pub write_keystore: WriteKeystoreFn,
    pub move_task_to_back: MoveTaskToBackFn,
    pub call_audio_set: CallAudioSetFn,
    pub call_audio_speakerphone: CallAudioSpeakerFn,
    pub call_audio_speakerphone_on: CallAudioSpeakerOnFn,
}

static HOOKS: OnceLock<PlatformHooks> = OnceLock::new();
static IME_BOTTOM_INSET_PX: AtomicI32 = AtomicI32::new(0);
static IME_OPEN: AtomicBool = AtomicBool::new(false);
static IME_CLOSED_MS: AtomicI64 = AtomicI64::new(0);
static IME_REFRESH_CB: Mutex<Option<ImeRefreshFn>> = Mutex::new(None);

/// Intents the OS delivered while no UI was ready to take them: notification
/// taps carry a room to open (latest tap wins), warm deep links a bounded URL
/// queue. JNI callbacks land on binder threads, so they queue here and the
/// store drains on its own cadence, after sign-in when the account is known.
static PENDING_ROOM_OPEN: Mutex<Option<String>> = Mutex::new(None);
static PENDING_LINKS: Mutex<std::collections::VecDeque<String>> =
    Mutex::new(std::collections::VecDeque::new());

const MAX_PENDING_LINKS: usize = 8;
const MAX_EXTERNAL_LEN: usize = 4096;

/// How long after the IME was seen to close the Back key still counts as
/// "dismiss the keyboard" rather than "leave the app". Covers the race where
/// the inset listener reports 0 before the Escape event is dispatched.
const IME_CLOSED_GRACE_MS: i64 = 400;

fn now_unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Registers the mobile platform hooks once at startup before opening the GPUI window.
pub fn install(hooks: PlatformHooks) {
    let _ = HOOKS.set(hooks);
}

pub fn set_ime_bottom_inset_px(px: i32) {
    let clamped = px.max(0);
    if clamped > 0 {
        IME_OPEN.store(true, Ordering::Release);
    } else {
        // Only stamp the close when the IME was actually open, so stray 0
        // reports at startup don't arm the Back grace window.
        if IME_OPEN.swap(false, Ordering::AcqRel) {
            IME_CLOSED_MS.store(now_unix_ms(), Ordering::Release);
        }
    }
    if IME_BOTTOM_INSET_PX.swap(clamped, Ordering::AcqRel) != clamped
        && let Ok(guard) = IME_REFRESH_CB.lock()
        && let Some(cb) = guard.as_ref()
    {
        cb();
    }
}

pub fn ime_bottom_inset_px() -> i32 {
    IME_BOTTOM_INSET_PX.load(Ordering::Acquire)
}

/// Whether the IME counts as active for Back-key purposes: either it is still
/// reported open or it was seen to close within the grace window (the Back →
/// hide-IME → Escape race).
pub fn ime_active() -> bool {
    if IME_OPEN.load(Ordering::Acquire) {
        return true;
    }
    let closed = IME_CLOSED_MS.load(Ordering::Acquire);
    closed > 0 && now_unix_ms() - closed < IME_CLOSED_GRACE_MS
}

pub fn register_ime_refresh(cb: ImeRefreshFn) {
    if let Ok(mut guard) = IME_REFRESH_CB.lock() {
        *guard = Some(cb);
    }
}

/// Records the room a notification tap asked to open (latest tap wins).
pub fn push_room_open(room: &str) {
    if room.is_empty() || room.len() > MAX_EXTERNAL_LEN {
        return;
    }
    if let Ok(mut guard) = PENDING_ROOM_OPEN.lock() {
        *guard = Some(room.to_owned());
    }
}

/// Takes the pending room open, if any.
pub fn take_room_open() -> Option<String> {
    PENDING_ROOM_OPEN
        .lock()
        .ok()
        .and_then(|mut guard| guard.take())
}

/// Queues a deep link that arrived while the app was already running.
pub fn push_pending_link(link: &str) {
    if link.is_empty() || link.len() > MAX_EXTERNAL_LEN {
        return;
    }
    if let Ok(mut guard) = PENDING_LINKS.lock() {
        if guard.len() >= MAX_PENDING_LINKS {
            guard.pop_front();
        }
        guard.push_back(link.to_owned());
    }
}

/// Takes every queued link, oldest first.
pub fn drain_pending_links() -> Vec<String> {
    PENDING_LINKS
        .lock()
        .map(|mut guard| guard.drain(..).collect())
        .unwrap_or_default()
}

pub fn open_url(url: &str) -> anyhow::Result<()> {
    let hooks = HOOKS
        .get()
        .ok_or_else(|| anyhow::anyhow!("platform URL hook is not installed"))?;
    (hooks.open_url)(url)
}

pub fn show_notification(title: &str, body: &str, room_id: Option<&str>) {
    if let Some(hooks) = HOOKS.get() {
        (hooks.show_notification)(title, body, room_id);
    }
}

pub fn read_keystore() -> anyhow::Result<Option<Vec<u8>>> {
    let hooks = HOOKS
        .get()
        .ok_or_else(|| anyhow::anyhow!("Android Keystore hook is not installed"))?;
    (hooks.read_keystore)()
}

pub fn write_keystore(secret: &[u8]) -> anyhow::Result<()> {
    let hooks = HOOKS
        .get()
        .ok_or_else(|| anyhow::anyhow!("Android Keystore hook is not installed"))?;
    (hooks.write_keystore)(secret)
}

pub fn move_task_to_back() {
    if let Some(hooks) = HOOKS.get() {
        (hooks.move_task_to_back)();
    }
}

/// Enters or leaves call audio mode on platforms that need it (Android's
/// communication mode, audio focus and foreground service). No-op elsewhere.
pub fn call_audio_set(in_call: bool, camera_on: bool) {
    if let Some(hooks) = HOOKS.get() {
        (hooks.call_audio_set)(in_call, camera_on);
    }
}

/// Routes call audio to the loudspeaker or back; returns the state applied.
/// No-op platforms report `false`.
pub fn call_audio_speakerphone(on: bool) -> bool {
    HOOKS
        .get()
        .map(|hooks| (hooks.call_audio_speakerphone)(on))
        .unwrap_or(false)
}

/// Whether call audio currently routes to the loudspeaker.
pub fn call_audio_speakerphone_on() -> bool {
    HOOKS
        .get()
        .map(|hooks| (hooks.call_audio_speakerphone_on)())
        .unwrap_or(false)
}
