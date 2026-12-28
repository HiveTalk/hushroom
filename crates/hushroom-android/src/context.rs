//! A `Context` and `JavaVM` for JNI calls made with or without an attached
//! `Activity`: the background sync worker (and later the push service) runs
//! in the app process without one. The worker stores the application context
//! and VM here without polluting `gpui_mobile`'s `HOST_ACTIVITY` slot, so
//! helpers that require a real `Activity` never receive an `Application`.

use std::sync::{Mutex, OnceLock};

use gpui_mobile::android::jni as jni_helpers;
use jni::objects::{JClass, JObject, JValue};

static APP_VM: OnceLock<jni::JavaVM> = OnceLock::new();
static APP_CONTEXT: Mutex<Option<jni::refs::Global<JObject<'static>>>> = Mutex::new(None);

/// Stores the application context and `JavaVM` a headless entry point was given.
pub fn set_app_context(env: &jni::Env<'_>, context: &JObject<'_>) -> Result<(), String> {
    if let Ok(vm) = env.get_java_vm() {
        let _ = APP_VM.set(vm);
    }
    let global = env.new_global_ref(context).map_err(|e| e.to_string())?;
    *APP_CONTEXT
        .lock()
        .map_err(|_| "context lock poisoned".to_string())? = Some(global);
    Ok(())
}

/// Runs `f` with an attached `jni::Env`, using `gpui_mobile`'s VM when the UI
/// initialized it or the headless `APP_VM` otherwise.
pub fn with_env<T>(f: impl FnOnce(&mut jni::Env<'_>) -> Result<T, String>) -> Result<T, String> {
    if !jni_helpers::java_vm().is_null() {
        return jni_helpers::with_env(f);
    }
    let vm = APP_VM
        .get()
        .ok_or_else(|| "JavaVM not initialized".to_string())?;
    let mut out: Option<Result<T, String>> = None;
    vm.attach_current_thread(|env: &mut jni::Env<'_>| -> Result<(), jni::errors::Error> {
        out = Some(f(env));
        Ok(())
    })
    .map_err(|e| e.to_string())?;
    out.unwrap_or_else(|| Err("attach_current_thread did not run closure".to_string()))
}

/// Only the running `Activity`, failing when headless. Use this for JNI
/// methods whose Java parameter is `android.app.Activity` rather than `Context`.
pub fn activity<'local>(env: &jni::Env<'local>) -> Result<JObject<'local>, String> {
    jni_helpers::activity(env)
}

/// The running `Activity` when there is one, else the stored application
/// `Context`. Only for Java helpers declared to accept `android.content.Context`.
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

/// Loads an app class through `context(env).getClassLoader()`, working both in
/// the `Activity` and in a headless `WorkManager` worker.
pub fn find_app_class<'local>(
    env: &mut jni::Env<'local>,
    class_name: &str,
) -> Result<JClass<'local>, String> {
    let ctx = context(env)?;
    let loader = env
        .call_method(
            &ctx,
            jni::jni_str!("getClassLoader"),
            jni::jni_sig!("()Ljava/lang/ClassLoader;"),
            &[],
        )
        .and_then(|v| v.l())
        .map_err(|e| {
            env.exception_clear();
            format!("getClassLoader failed: {e}")
        })?;
    let jname = env.new_string(class_name).map_err(|e| e.to_string())?;
    let loaded = env
        .call_method(
            &loader,
            jni::jni_str!("loadClass"),
            jni::jni_sig!("(Ljava/lang/String;)Ljava/lang/Class;"),
            &[JValue::Object(&jname)],
        )
        .and_then(|v| v.l())
        .map_err(|e| {
            env.exception_clear();
            format!("loadClass({class_name}) failed: {e}")
        })?;
    env.cast_local::<JClass<'local>>(loaded)
        .map_err(|e| e.to_string())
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
    let cls = find_app_class(env, "org.hivetalk.hushroom.HushroomNotify")?;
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
