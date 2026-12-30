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

    #[link(name = "AVFAudio", kind = "framework")]
    unsafe extern "C" {
        // The canonical category/mode objects AVFAudio exports. iOS 26's
        // AVAudioSession → MediaExperience translation resolves these by
        // identity: a runtime-built NSString with identical contents is
        // rejected with "Failed to translate AVAS category", which is what
        // kept every PlayAndRecord session attempt on SoloAmbient.
        static AVAudioSessionCategoryPlayAndRecord: *mut AnyObject;
        static AVAudioSessionModeVoiceChat: *mut AnyObject;
    }

    /// Points the audio session at a two-way call. Idempotent and cheap;
    /// WebRTC refines the session further once its own unit is up.
    fn configure_session_for_calls() {
        // SAFETY: every receiver here is a shared, never-null system object or
        // an exported AVFAudio constant, and the NSError out-params are
        // written through valid stack pointers.
        unsafe {
            let session: *mut AnyObject = msg_send![class!(AVAudioSession), sharedInstance];
            if session.is_null() {
                return;
            }
            // Pass the canonical AVFAudio constant objects, not strings
            // built here: the MX translation layer resolves them by
            // identity and rejects lookalike values.
            let category = AVAudioSessionCategoryPlayAndRecord;
            let mode = AVAudioSessionModeVoiceChat;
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

    /// Repairs the process-wide WebRTC call-audio configuration once at
    /// startup.
    ///
    /// LiveKit's libwebrtc fork builds `+[RTCAudioSessionConfiguration
    /// webRTCConfiguration]` from whatever AVAudioSession category and mode
    /// are current the first time the class initializes — upstream webrtc
    /// hardcodes PlayAndRecord/VoiceChat instead. The first touch lands while
    /// the session is still SoloAmbient/Default, baking an invalid
    /// SoloAmbient + AllowBluetoothHFP combination into the shared config.
    /// Every later `configureWebRTCSession` then fails with -12981, which is
    /// what kills both microphone capture and remote playout on calls.
    ///
    /// The configuration is a shared mutable singleton, so correcting its
    /// category and mode here makes WebRTC apply a valid session whenever a
    /// call actually starts, regardless of what the session looked like at
    /// first use. Category options are left alone: the iOS 26 SDK init path
    /// already stores AllowBluetoothHFP, and any other value still forms a
    /// valid PlayAndRecord session.
    pub fn fix_webrtc_audio_config() {
        use objc2::runtime::AnyClass;
        let Some(cls) = AnyClass::get(c"RTCAudioSessionConfiguration") else {
            eprintln!("hushroom-ios: RTCAudioSessionConfiguration class not found");
            return;
        };
        // SAFETY: `webRTCConfiguration` is a class method returning the
        // shared configuration instance (never null once the class
        // initializes), and the property setters take the same object/NSUInteger
        // shapes AVAudioSession uses. The instance is a static singleton —
        // not owned, not released here.
        unsafe {
            let config: *mut AnyObject = msg_send![cls, webRTCConfiguration];
            if config.is_null() {
                eprintln!("hushroom-ios: webRTCConfiguration returned nil");
                return;
            }
            let category = AVAudioSessionCategoryPlayAndRecord;
            let mode = AVAudioSessionModeVoiceChat;
            let _: () = msg_send![config, setCategory: category];
            let _: () = msg_send![config, setMode: mode];
            eprintln!("hushroom-ios: WebRTC audio config set to PlayAndRecord/VoiceChat");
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
