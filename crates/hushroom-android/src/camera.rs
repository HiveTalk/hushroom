//! JNI bridge to `org.hivetalk.hushroom.HushroomCamera` (Camera2 frame pump).

#[cfg(all(target_os = "android", feature = "voice"))]
mod imp {
    use std::{
        ffi::c_void,
        sync::atomic::{AtomicU64, Ordering},
    };

    use gpui_mobile::android::jni as jni_helpers;
    use hushroom_core::camera::android::{self, Driver};
    use jni::objects::{JByteBuffer, JObject, JObjectArray, JString, JValue};

    const HELPER_CLASS: &str = "org.hivetalk.hushroom.HushroomCamera";

    static FRAME_COUNT: AtomicU64 = AtomicU64::new(0);

    /// Installs the camera driver `hushroom-core`'s `camera::android` module
    /// calls into, once at startup.
    pub fn install_driver() {
        let driver = Driver {
            list: Box::new(list_cameras),
            start: Box::new(start_capture),
            stop: Box::new(stop_capture),
        };
        if let Err(_) = android::install_driver(driver) {
            log::warn!("Android camera driver already installed");
        }
    }

    fn helper_class<'local>(
        env: &mut jni::Env<'local>,
    ) -> Result<jni::objects::JClass<'local>, String> {
        jni_helpers::find_app_class(env, HELPER_CLASS)
    }

    fn list_cameras() -> Vec<hushroom_core::voice::Device> {
        jni_helpers::with_env(|env| {
            let activity = jni_helpers::activity(env)?;
            let cls = helper_class(env)?;
            let result = env
                .call_static_method(
                    &cls,
                    jni::jni_str!("listCameras"),
                    jni::jni_sig!("(Landroid/content/Context;)[Ljava/lang/String;"),
                    &[JValue::Object(&activity)],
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
                let element = arr
                    .get_element(env, i)
                    .map_err(|e| e.to_string())?;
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
            log::info!("camera::list -> {} device(s)", devices.len());
            Ok(devices)
        })
        .unwrap_or_default()
    }

    fn start_capture(
        camera_id: &str,
        (width, height, fps): hushroom_core::camera::Size,
        session: u64,
    ) -> Result<(), String> {
        log::info!(
            "camera::start id={camera_id} {}x{}@{} session={session}",
            width,
            height,
            fps
        );
        jni_helpers::with_env(|env| {
            let activity = jni_helpers::activity(env)?;
            let cls = helper_class(env)?;
            let id = env.new_string(camera_id).map_err(|e| e.to_string())?;
            env.call_static_method(
                &cls,
                jni::jni_str!("startCapture"),
                jni::jni_sig!(
                    "(Landroid/content/Context;Ljava/lang/String;IIIJ)V"
                ),
                &[
                    JValue::Object(&activity),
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
        let _ = jni_helpers::with_env(|env| {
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

    /// `HushroomCamera`'s per-frame callback: copies nothing, hands the
    /// plane pointers to `hushroom-core`, which reads them before returning.
    ///
    /// # Safety
    /// Called by JNI with valid `java.nio.ByteBuffer` direct buffers whose
    /// backing memory outlives the call.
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
    ) {
        let frames = FRAME_COUNT.fetch_add(1, Ordering::Relaxed);
        if frames % 300 == 0 {
            log::info!(
                "camera frame #{} {}x{} strides y[{}/{}] u[{}/{}] v[{}/{}]",
                frames,
                width,
                height,
                y_row_stride,
                y_pix_stride,
                u_row_stride,
                u_pix_stride,
                v_row_stride,
                v_pix_stride
            );
        }
        let _ = jni_helpers::with_env(|env| {
            let addresses = |raw: *mut c_void| -> Result<*const u8, String> {
                if raw.is_null() {
                    return Ok(std::ptr::null());
                }
                let obj = unsafe { JObject::from_raw(env, raw as jni::sys::jobject) };
                let buf = env
                    .cast_local::<JByteBuffer<'_>>(obj)
                    .map_err(|e| e.to_string())?;
                let addr = env.get_direct_buffer_address(&buf).map_err(|e| e.to_string())?;
                Ok(addr as *const u8)
            };
            let (y_ptr, u_ptr, v_ptr) = (addresses(y)?, addresses(u)?, addresses(v)?);
            if frames == 0 {
                log::info!(
                    "camera frame0 ptrs y={:p} u={:p} v={:p} uv_same={}",
                    y_ptr,
                    u_ptr,
                    v_ptr,
                    u_ptr == v_ptr
                );
            }
            // SAFETY: the ByteBuffers are direct camera-image planes, valid
            // until HushroomCamera closes the Image after this call returns;
            // `deliver_frame` only reads them during the call.
            unsafe {
                android::deliver_frame(
                    session as u64,
                    y_ptr,
                    y_row_stride,
                    y_pix_stride,
                    u_ptr,
                    u_row_stride,
                    u_pix_stride,
                    v_ptr,
                    v_row_stride,
                    v_pix_stride,
                    width,
                    height,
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
        let _ = jni_helpers::with_env(|env| {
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
