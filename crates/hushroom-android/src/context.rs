//! A `Context` for JNI calls made while no Activity exists: the background
//! sync worker (and later the push service) runs in the app process without
//! one. The worker stores the application context here; callers get the
//! Activity when one is attached and this otherwise.

use std::sync::Mutex;

use gpui_mobile::android::jni as jni_helpers;
use jni::objects::{JObject, JValue};

static APP_CONTEXT: Mutex<Option<jni::refs::Global<JObject<'static>>>> = Mutex::new(None);

/// Stores the application context a headless entry point was given.
pub fn set_app_context(env: &jni::Env<'_>, context: &JObject<'_>) -> Result<(), String> {
    let global = env.new_global_ref(context).map_err(|e| e.to_string())?;
    *APP_CONTEXT
        .lock()
        .map_err(|_| "context lock poisoned".to_string())? = Some(global);
    Ok(())
}

/// The running Activity when there is one, else the stored application
/// context. Java helpers take `Context`, so either satisfies them; helpers
/// that need an `Activity` keep calling [`jni_helpers::activity`] directly.
pub fn context<'local>(env: &jni::Env<'local>) -> Result<JObject<'local>, String> {
    if let Ok(activity) = jni_helpers::activity(env) {
        return Ok(activity);
    }
    let guard = APP_CONTEXT
        .lock()
        .map_err(|_| "context lock poisoned".to_string())?;
    let global = guard
        .as_ref()
        .ok_or_else(|| "no application context".to_string())?;
    // SAFETY: the global reference keeps the object alive; `from_raw` only
    // borrows it for this call, as `jni_helpers::activity` does.
    Ok(unsafe { JObject::from_raw(env, global.as_obj().as_raw()) })
}

/// Shows a notification through `HushroomNotify`, which works with any
/// context — the Activity when one is attached, the stored application
/// context otherwise. It is also the only path that sets a content intent,
/// so a tap can name the room to open.
pub fn notify(
    env: &mut jni::Env<'_>,
    id: i32,
    title: &str,
    body: &str,
    payload: Option<&str>,
) -> Result<(), String> {
    let context = context(env)?;
    let cls = jni_helpers::find_app_class(env, "org.hivetalk.hushroom.HushroomNotify")?;
    let title = env.new_string(title).map_err(|e| e.to_string())?;
    let body = env.new_string(body).map_err(|e| e.to_string())?;
    let payload = payload
        .map(|payload| env.new_string(payload))
        .transpose()
        .map_err(|e| e.to_string())?;
    let null = JObject::null();
    let payload = payload
        .as_ref()
        .map_or(JValue::Object(&null), |s| JValue::Object(s));
    env.call_static_method(
        &cls,
        jni::jni_str!("show"),
        jni::jni_sig!(
            "(Landroid/content/Context;ILjava/lang/String;Ljava/lang/String;Ljava/lang/String;)V"
        ),
        &[
            JValue::Object(&context),
            JValue::Int(id),
            JValue::Object(&title),
            JValue::Object(&body),
            payload,
        ],
    )
    .map(|_| ())
    .map_err(|e| {
        env.exception_clear();
        e.to_string()
    })
}
