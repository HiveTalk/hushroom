//! Notification taps and warm deep links from `HushroomActivity`: forwarded
//! into `platform_hooks`' bounded slots without logging room IDs or secret URIs.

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
        hushroom::platform_hooks::push_room_open(&room);
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_hivetalk_hushroom_HushroomActivity_nativeOnDeepLinkUrl<
        'caller,
    >(
        mut unowned_env: jni::EnvUnowned<'caller>,
        _class: JClass<'caller>,
        url: JString<'caller>,
    ) {
        let url = unowned_env
            .with_env(|env| -> Result<String, jni::errors::Error> {
                Ok(jni_helpers::get_string(env, &url))
            })
            .resolve::<jni::errors::ThrowRuntimeExAndDefault>();
        if url.is_empty() {
            return;
        }
        hushroom::platform_hooks::push_pending_link(&url);
    }
}
