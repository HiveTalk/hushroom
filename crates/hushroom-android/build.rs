fn main() {
    #[cfg(feature = "voice")]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        // Cargo only forwards `cargo:rustc-link-arg` from the top-level cdylib
        // build script. Invoke `webrtc-sys-build` here so `libwebrtc.a`'s
        // `Java_livekit_org_webrtc_*` JNI symbols are retained and exported in
        // `libhushroom_android.so`.
        webrtc_sys_build::configure_jni_symbols()
            .expect("failed to configure Android WebRTC JNI symbols");
    }
}
