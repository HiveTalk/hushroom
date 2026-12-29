//! iOS microphone permission and audio session bridge for voice calls, the
//! counterpart of Android's `HushroomCallAudio` `RECORD_AUDIO` prompt and
//! audio-mode switch. The system decides once per app install — undetermined
//! prompts, a later denial is sticky — so the hook just forwards gpui-mobile's
//! blocking request: hushroom-core already calls it off a background thread
//! (`spawn_blocking` in `cordn_voice`), which the channel wait inside
//! `request_permission` relies on.
//!
//! The category dance matters as much as the permission: an app boots into a
//! playback-only audio session, and WebRTC's voice-processing unit cannot open
//! the microphone until the session accepts recording. `playAndRecord` covers
//! both directions of a call, and `.voiceChat` mode asks for the echo
//! cancellation a speakerphone call needs.

#[cfg(target_os = "ios")]
mod imp {
    use gpui_mobile::packages::permission_handler::{
        Permission, PermissionStatus, request_permission,
    };
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    #[link(name = "AVFoundation", kind = "framework")]
    unsafe extern "C" {}

    fn nsstring(text: &std::ffi::CStr) -> *mut AnyObject {
        // SAFETY: `stringWithUTF8String:` reads a null-terminated UTF-8
        // pointer, which a `CStr` always is, and returns an autoreleased
        // object we hand straight to the following message send.
        unsafe { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] }
    }

    /// Points the audio session at a two-way call. Idempotent and cheap;
    /// WebRTC refines the session further once its own unit is up.
    fn configure_session_for_calls() {
        // SAFETY: every receiver here is a shared, never-null system object or
        // a freshly created autoreleased NSString, and the NSError out-params
        // are written through valid stack pointers.
        unsafe {
            let session: *mut AnyObject = msg_send![class!(AVAudioSession), sharedInstance];
            if session.is_null() {
                return;
            }
            let category = nsstring(c"AVAudioSessionCategoryPlayAndRecord");
            let mode = nsstring(c"AVAudioSessionModeVoiceChat");
            let mut error: *mut AnyObject = std::ptr::null_mut();
            let _: bool = msg_send![session,
                setCategory: category,
                mode: mode,
                options: 0usize,
                error: &mut error
            ];
            let mut error: *mut AnyObject = std::ptr::null_mut();
            let _: bool = msg_send![session, setActive: true, error: &mut error];
        }
    }

    pub fn ensure_mic_permission() -> bool {
        let granted = matches!(
            request_permission(Permission::Microphone),
            Ok(PermissionStatus::Granted)
        );
        if granted {
            configure_session_for_calls();
        }
        granted
    }
}

#[cfg(target_os = "ios")]
pub use imp::*;
