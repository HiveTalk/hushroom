//! JNI bridge to `org.hivetalk.hushroom.HushroomKeystore` (AndroidKeyStore AES-256-GCM).

#[cfg(target_os = "android")]
mod imp {
    use anyhow::{Context, Result, anyhow};
    use jni::objects::{JByteArray, JValue};

    const HELPER_CLASS: &str = "org.hivetalk.hushroom.HushroomKeystore";

    pub fn read_secret() -> Result<Option<Vec<u8>>> {
        crate::context::with_env(|env| {
            let ctx = crate::context::context(env)?;
            let cls = crate::context::find_app_class(env, HELPER_CLASS)?;
            let result = env
                .call_static_method(
                    &cls,
                    jni::jni_str!("readSecret"),
                    jni::jni_sig!("(Landroid/content/Context;)[B"),
                    &[JValue::Object(&ctx)],
                )
                .map_err(|e| {
                    env.exception_clear();
                    e.to_string()
                })?;
            let obj = result.l().map_err(|e| e.to_string())?;
            if obj.is_null() {
                return Ok(None);
            }
            let arr = env
                .cast_local::<JByteArray<'_>>(obj)
                .map_err(|e| e.to_string())?;
            let bytes = env.convert_byte_array(&arr).map_err(|e| e.to_string())?;
            Ok(Some(bytes))
        })
        .map_err(|err| anyhow!("Android Keystore read failed: {err}"))
    }

    pub fn write_secret(secret: &[u8]) -> Result<()> {
        crate::context::with_env(|env| {
            let ctx = crate::context::context(env)?;
            let cls = crate::context::find_app_class(env, HELPER_CLASS)?;
            let arr = env
                .byte_array_from_slice(secret)
                .map_err(|e| e.to_string())?;
            env.call_static_method(
                &cls,
                jni::jni_str!("writeSecretIfAbsent"),
                jni::jni_sig!("(Landroid/content/Context;[B)V"),
                &[JValue::Object(&ctx), JValue::Object(&arr)],
            )
            .map_err(|e| {
                env.exception_clear();
                e.to_string()
            })?;
            Ok(())
        })
        .map_err(|err| anyhow!("Android Keystore write failed: {err}"))
        .context("sealing device key in Android Keystore")
    }

    pub fn install_ime_inset_watcher() {
        let _ = crate::context::with_env(|env| {
            // Strictly requires an `android.app.Activity` — never pass an Application context.
            let activity = crate::context::activity(env)?;
            let cls = crate::context::find_app_class(env, HELPER_CLASS)?;
            let _ = env.call_static_method(
                &cls,
                jni::jni_str!("installImeInsetWatcher"),
                jni::jni_sig!("(Landroid/app/Activity;)V"),
                &[JValue::Object(&activity)],
            );
            env.exception_clear();
            Ok(())
        });
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_hivetalk_hushroom_HushroomKeystore_nativeOnImeInsetChanged(
        _env: *mut std::ffi::c_void,
        _class: *mut std::ffi::c_void,
        bottom_px: i32,
    ) {
        hushroom::platform_hooks::set_ime_bottom_inset_px(bottom_px);
    }

    pub fn move_task_to_back() {
        let _ = crate::context::with_env(|env| {
            // Strictly requires an `android.app.Activity` — never pass an Application context.
            let activity = crate::context::activity(env)?;
            let cls = crate::context::find_app_class(env, HELPER_CLASS)?;
            let _ = env.call_static_method(
                &cls,
                jni::jni_str!("moveTaskToBack"),
                jni::jni_sig!("(Landroid/app/Activity;)V"),
                &[JValue::Object(&activity)],
            );
            env.exception_clear();
            Ok(())
        });
    }

    #[cfg(feature = "voice")]
    pub fn init_webrtc_context() -> bool {
        crate::context::with_env(|env| {
            let ctx = crate::context::context(env)?;
            let cls = crate::context::find_app_class(env, HELPER_CLASS)?;
            let result = env
                .call_static_method(
                    &cls,
                    jni::jni_str!("initWebRtcContext"),
                    jni::jni_sig!("(Landroid/content/Context;)Z"),
                    &[JValue::Object(&ctx)],
                )
                .map_err(|e| {
                    env.exception_clear();
                    e.to_string()
                })?;
            result.z().map_err(|e| e.to_string())
        })
        .unwrap_or(false)
    }
}

#[cfg(all(target_os = "android", feature = "voice"))]
pub use imp::init_webrtc_context;
#[cfg(target_os = "android")]
pub use imp::{install_ime_inset_watcher, move_task_to_back, read_secret, write_secret};
