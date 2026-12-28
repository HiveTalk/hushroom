//! Notification taps: `HushroomActivity` forwards the `hushroom_room` intent
//! extra here, and the value lands in `platform_hooks`' pending queue for the
//! store to drain once the signed-in UI can act on it.

#[cfg(target_os = "android")]
mod imp {
    use gpui_mobile::android::jni as jni_helpers;
    use jni::objects::{JClass, JString};

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_hivetalk_hushroom_HushroomActivity_nativeOnRoomTap<'caller>(
        mut unowned_env: jni::EnvUnowned<'caller>,
        _class: JClass<'caller>,
        room: JString<'caller>,
    ) {
        let room = unowned_env
            .with_env(|env| -> Result<String, jni::errors::Error> {
                Ok(jni_helpers::get_string(env, &room))
            })
            .resolve::<jni::errors::ThrowRuntimeExAndDefault>();
        if room.is_empty() {
            return;
        }
        log::info!("notification tap: open room {room}");
        hushroom::platform_hooks::push_room_open(&room);
    }
}
