//! JNI bridge to `org.hivetalk.hushroom.HushroomKeystore` (AndroidKeyStore AES-256-GCM).

#[cfg(target_os = "android")]
mod imp {
    use anyhow::{Context, Result, anyhow};
    use gpui_mobile::android::jni as jni_helpers;
    use jni::objects::{JByteArray, JValue};

    const HELPER_CLASS: &str = "org.hivetalk.hushroom.HushroomKeystore";

    pub fn read_secret() -> Result<Option<Vec<u8>>> {
        jni_helpers::with_env(|env| {
            let activity = jni_helpers::activity(env)?;
            let cls = jni_helpers::find_app_class(env, HELPER_CLASS)?;
            let result = env
                .call_static_method(
                    &cls,
                    jni::jni_str!("readSecret"),
                    jni::jni_sig!("(Landroid/content/Context;)[B"),
                    &[JValue::Object(&activity)],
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
        jni_helpers::with_env(|env| {
            let activity = jni_helpers::activity(env)?;
            let cls = jni_helpers::find_app_class(env, HELPER_CLASS)?;
            let arr = env
                .byte_array_from_slice(secret)
                .map_err(|e| e.to_string())?;
            env.call_static_method(
                &cls,
                jni::jni_str!("writeSecretIfAbsent"),
                jni::jni_sig!("(Landroid/content/Context;[B)V"),
                &[JValue::Object(&activity), JValue::Object(&arr)],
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
}

#[cfg(target_os = "android")]
pub use imp::{read_secret, write_secret};
