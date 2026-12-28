//! JNI bridge to `org.hivetalk.hushroom.HushroomCamera` (Camera2 frame pump).

#[cfg(all(target_os = "android", feature = "voice"))]
mod imp {
    use std::ffi::c_void;

    use gpui_mobile::android::jni as jni_helpers;
    use hushroom_core::camera::android::{self, Driver};
    use jni::objects::{JByteBuffer, JObject, JObjectArray, JString, JValue};

    const HELPER_CLASS: &str = "org.hivetalk.hushroom.HushroomCamera";

    /// Installs the camera driver `hushroom-core`'s `camera::android` module
    /// calls into, once at startup.
    pub fn install_driver() {
        let driver = Driver {
            list: Box::new(list_cameras),
            start: Box::new(start_capture),
            stop: Box::new(stop_capture),
        };
        if android::install_driver(driver).is_err() {
            log::warn!("Android camera driver already installed");
        }
    }

    fn helper_class<'local>(
        env: &mut jni::Env<'local>,
    ) -> Result<jni::objects::JClass<'local>, String> {
        crate::context::find_app_class(env, HELPER_CLASS)
    }

    fn list_cameras() -> Vec<hushroom_core::voice::Device> {
        crate::context::with_env(|env| {
            let ctx = crate::context::context(env)?;
            let cls = helper_class(env)?;
            let result = env
                .call_static_method(
                    &cls,
                    jni::jni_str!("listCameras"),
                    jni::jni_sig!("(Landroid/content/Context;)[Ljava/lang/String;"),
                    &[JValue::Object(&ctx)],
                )
                .map_err(|e| {
                    env.exception_clear();
                    e.to_string()
                })?;
            let obj = result.l().map_err(|e| e.to_string())?;
            if obj.is_null() {
                return Ok(Vec::new());
            }
            let arr = env
                .cast_local::<JObjectArray<'_, JString<'_>>>(obj)
                .map_err(|e| e.to_string())?;
            let len = arr.len(env).map_err(|e| e.to_string())?;
            let mut devices = Vec::with_capacity(len);
            for i in 0..len {
                let element = arr.get_element(env, i).map_err(|e| e.to_string())?;
                if element.is_null() {
                    continue;
                }
                let text = jni_helpers::get_string(env, &element);
                if let Some((id, name)) = text.split_once('|') {
                    devices.push(hushroom_core::voice::Device {
                        id: id.to_owned(),
                        name: name.to_owned(),
                    });
                }
            }
            Ok(devices)
        })
        .unwrap_or_default()
    }

    fn start_capture(
        camera_id: &str,
        (width, height, fps): hushroom_core::camera::Size,
        session: u64,
    ) -> Result<(), String> {
        crate::context::with_env(|env| {
            let ctx = crate::context::context(env)?;
            let cls = helper_class(env)?;
            let id = env.new_string(camera_id).map_err(|e| e.to_string())?;
            env.call_static_method(
                &cls,
                jni::jni_str!("startCapture"),
                jni::jni_sig!("(Landroid/content/Context;Ljava/lang/String;IIIJ)V"),
                &[
                    JValue::Object(&ctx),
                    JValue::Object(&id),
                    JValue::Int(width as i32),
                    JValue::Int(height as i32),
                    JValue::Int(fps as i32),
                    JValue::Long(session as i64),
                ],
            )
            .map_err(|e| {
                env.exception_clear();
                e.to_string()
            })?;
            Ok(())
        })
    }

    fn stop_capture(session: u64) {
        let _ = crate::context::with_env(|env| {
            let cls = helper_class(env)?;
            env.call_static_method(
                &cls,
                jni::jni_str!("stopCapture"),
                jni::jni_sig!("(J)V"),
                &[JValue::Long(session as i64)],
            )
            .map_err(|e| {
                env.exception_clear();
                e.to_string()
            })?;
            Ok(())
        });
    }

    /// `HushroomCamera`'s per-frame callback: validates direct `ByteBuffer`
    /// capacities and hands the plane pointers to `hushroom-core`, which reads
    /// them before returning.
    ///
    /// # Safety
    /// Called by JNI with `java.nio.ByteBuffer` direct buffers whose backing
    /// memory outlives the call.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn Java_org_hivetalk_hushroom_HushroomCamera_nativeCameraFrame(
        _env: *mut c_void,
        _class: *mut c_void,
        session: i64,
        y: *mut c_void,
        y_row_stride: i32,
        y_pix_stride: i32,
        u: *mut c_void,
        u_row_stride: i32,
        u_pix_stride: i32,
        v: *mut c_void,
        v_row_stride: i32,
        v_pix_stride: i32,
        width: i32,
        height: i32,
        rotation: i32,
    ) {
        let _ = crate::context::with_env(|env| {
            let plane_span = |raw: *mut c_void| -> Result<(*const u8, usize), String> {
                if raw.is_null() {
                    return Ok((std::ptr::null(), 0));
                }
                let obj = unsafe { JObject::from_raw(env, raw as jni::sys::jobject) };
                let buf = env
                    .cast_local::<JByteBuffer<'_>>(obj)
                    .map_err(|e| e.to_string())?;
                let addr = env
                    .get_direct_buffer_address(&buf)
                    .map_err(|e| e.to_string())?;
                let cap = env
                    .get_direct_buffer_capacity(&buf)
                    .map_err(|e| e.to_string())?;
                Ok((addr as *const u8, cap))
            };
            let ((y_ptr, y_cap), (u_ptr, u_cap), (v_ptr, v_cap)) =
                (plane_span(y)?, plane_span(u)?, plane_span(v)?);
            // SAFETY: each direct ByteBuffer stays open until HushroomCamera
            // closes the Image after this call returns, and `deliver_frame`
            // checks `*_cap` before reading any sample.
            unsafe {
                android::deliver_frame(
                    session as u64,
                    y_ptr,
                    y_cap,
                    y_row_stride,
                    y_pix_stride,
                    u_ptr,
                    u_cap,
                    u_row_stride,
                    u_pix_stride,
                    v_ptr,
                    v_cap,
                    v_row_stride,
                    v_pix_stride,
                    width,
                    height,
                    rotation,
                );
            }
            Ok(())
        });
    }

    /// `HushroomCamera`'s failure callback.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn Java_org_hivetalk_hushroom_HushroomCamera_nativeCameraError(
        _env: *mut c_void,
        _class: *mut c_void,
        session: i64,
        message: *mut c_void,
    ) {
        let _ = crate::context::with_env(|env| {
            let text = if message.is_null() {
                String::new()
            } else {
                let obj = unsafe { JObject::from_raw(env, message as jni::sys::jobject) };
                jni_helpers::get_string(env, &obj)
            };
            log::warn!("camera::error session={session}: {text}");
            android::deliver_error(session as u64, &text);
            Ok(())
        });
    }
}

#[cfg(all(target_os = "android", feature = "voice"))]
pub use imp::install_driver;
