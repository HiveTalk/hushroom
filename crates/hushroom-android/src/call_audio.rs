//! JNI bridge to `org.hivetalk.hushroom.HushroomCallAudio`: call audio mode,
//! audio focus, the call foreground service, and speakerphone routing.

use gpui_mobile::android::jni as jni_helpers;
use jni::objects::{JClass, JObject, JValue};

const HELPER_CLASS: &str = "org.hivetalk.hushroom.HushroomCallAudio";

fn helper_class<'local>(env: &mut jni::Env<'local>) -> Result<JClass<'local>, String> {
    jni_helpers::find_app_class(env, HELPER_CLASS)
}

fn context<'local>(env: &jni::Env<'local>) -> Result<JObject<'local>, String> {
    crate::context::context(env)
}

/// Enters or leaves call audio mode (communication mode, audio focus, the
/// call foreground service). `camera` adds the camera service type.
pub fn set_active(in_call: bool, camera: bool) {
    if let Err(e) = jni_helpers::with_env(|env| {
        let activity = context(env)?;
        let cls = helper_class(env)?;
        if in_call {
            env.call_static_method(
                &cls,
                jni::jni_str!("enterCall"),
                jni::jni_sig!("(Landroid/content/Context;Z)V"),
                &[JValue::Object(&activity), JValue::Bool(camera)],
            )
            .map_err(|e| {
                env.exception_clear();
                e.to_string()
            })?;
        } else {
            env.call_static_method(
                &cls,
                jni::jni_str!("exitCall"),
                jni::jni_sig!("(Landroid/content/Context;)V"),
                &[JValue::Object(&activity)],
            )
            .map_err(|e| {
                env.exception_clear();
                e.to_string()
            })?;
        }
        Ok(())
    }) {
        log::warn!("call_audio::set_active({in_call}, {camera}) failed: {e}");
    } else {
        log::info!("call_audio::set_active({in_call}, {camera}) ok");
    }
}

/// Routes call audio to the loudspeaker or back to the earpiece; returns the
/// state that took effect.
pub fn set_speakerphone(on: bool) -> bool {
    jni_helpers::with_env(|env| {
        let activity = context(env)?;
        let cls = helper_class(env)?;
        let result = env.call_static_method(
            &cls,
            jni::jni_str!("setSpeakerphone"),
            jni::jni_sig!("(Landroid/content/Context;Z)Z"),
            &[JValue::Object(&activity), JValue::Bool(on)],
        );
        match result {
            Ok(v) => Ok(v.z().unwrap_or(false)),
            Err(e) => {
                env.exception_clear();
                Err(e.to_string())
            }
        }
    })
    .unwrap_or_else(|e| {
        log::warn!("call_audio::set_speakerphone failed: {e}");
        false
    })
}

/// Whether call audio currently routes to the loudspeaker.
pub fn speakerphone_on() -> bool {
    jni_helpers::with_env(|env| {
        let activity = context(env)?;
        let cls = helper_class(env)?;
        let result = env.call_static_method(
            &cls,
            jni::jni_str!("isSpeakerphoneOn"),
            jni::jni_sig!("(Landroid/content/Context;)Z"),
            &[JValue::Object(&activity)],
        );
        match result {
            Ok(v) => Ok(v.z().unwrap_or(false)),
            Err(e) => {
                env.exception_clear();
                Err(e.to_string())
            }
        }
    })
    .unwrap_or(false)
}
