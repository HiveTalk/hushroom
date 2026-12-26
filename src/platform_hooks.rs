//! Runtime platform hooks injected by mobile shells (such as `hushroom-android`)
//! so the shared GPUI UI crate never depends directly on `gpui-mobile` or JNI.

#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use std::sync::OnceLock;

pub type OpenUrlFn = Box<dyn Fn(&str) -> anyhow::Result<()> + Send + Sync>;
pub type ShowNotificationFn = Box<dyn Fn(&str, &str, Option<&str>) + Send + Sync>;
pub type ReadKeystoreFn = Box<dyn Fn() -> anyhow::Result<Option<Vec<u8>>> + Send + Sync>;
pub type WriteKeystoreFn = Box<dyn Fn(&[u8]) -> anyhow::Result<()> + Send + Sync>;

pub struct PlatformHooks {
    pub open_url: OpenUrlFn,
    pub show_notification: ShowNotificationFn,
    pub read_keystore: ReadKeystoreFn,
    pub write_keystore: WriteKeystoreFn,
}

static HOOKS: OnceLock<PlatformHooks> = OnceLock::new();

/// Registers the mobile platform hooks once at startup before opening the GPUI window.
pub fn install(hooks: PlatformHooks) {
    let _ = HOOKS.set(hooks);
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
