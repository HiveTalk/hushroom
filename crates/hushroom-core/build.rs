//! Builds the picture converter, the video file reader and the cameras
//! against the libyuv, FFmpeg, libvpx, dav1d and WebRTC headers in the same
//! libwebrtc archive webrtc-sys links, so they match its code.

#[cfg(feature = "voice")]
use std::{env, path::PathBuf, process::Command};

fn main() {
    #[cfg(feature = "voice")]
    build_voice_shims();
}

#[cfg(feature = "voice")]
fn build_voice_shims() {
    for file in [
        "video.c",
        "video_android.c",
        "video_macos.m",
        "picture.c",
        "camera.cc",
    ] {
        println!("cargo:rerun-if-changed=native/{file}");
    }
    let webrtc_dir = webrtc_sys_build::webrtc_dir();
    let include = webrtc_dir.join("include");
    let third_party = include.join("third_party");
    if !third_party
        .join("libyuv/include/libyuv/convert_argb.h")
        .exists()
    {
        webrtc_sys_build::download_webrtc().unwrap();
    }
    let mut picture = cc::Build::new();
    picture
        .file("native/picture.c")
        .include(third_party.join("libyuv/include"))
        .warnings(true);
    use_clang_cl(&mut picture);
    picture.compile("hushroom_picture");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    // Linux captures through V4L2, and Windows through DirectShow, both in
    // the same module of the libwebrtc archive.
    if matches!(target_os.as_str(), "linux" | "windows") {
        let mut camera = cc::Build::new();
        camera
            .cpp(true)
            .file("native/camera.cc")
            .include(&include)
            .include(third_party.join("abseil-cpp"))
            .include(third_party.join("libyuv/include"))
            .std("c++20")
            .flag("-Wno-deprecated-declarations")
            // libwebrtc's headers mark some pointers and not others.
            .flag("-Wno-nullability-completeness")
            .warnings(true);
        use_clang_cl(&mut camera);
        if target_os == "windows" {
            // GitHub Actions windows-latest pairs VS 18 MSVC STL (14.52+) with LLVM 20 clang-cl.
            camera.define("_ALLOW_COMPILER_AND_STL_VERSION_MISMATCH", None);
        }
        // The toolchain sets its own hardening mode.
        for (key, value) in webrtc_sys_build::webrtc_defines() {
            if key != "_LIBCPP_HARDENING_MODE" {
                camera.define(&key, value.as_deref());
            }
        }
        camera.compile("hushroom_camera");
        // DirectShow's device list reads each camera's name and path as a
        // VARIANT; webrtc-sys links the rest.
        if target_os == "windows" {
            println!("cargo:rustc-link-lib=dylib=oleaut32");
        }
        if target_os == "linux" {
            // libwebrtc's XDG screencast_portal.o calls GIO/GObject/GLib symbols directly.
            println!("cargo:rustc-link-lib=dylib=gio-2.0");
            println!("cargo:rustc-link-lib=dylib=gobject-2.0");
            println!("cargo:rustc-link-lib=dylib=glib-2.0");
        }
    }
    if target_os == "macos" {
        // Ensure hushroom-core's own unit test binaries force-load libwebrtc Objective-C categories.
        println!("cargo:rustc-link-arg=-Wl,-ObjC");
    }
    if matches!(target_os.as_str(), "macos" | "ios") {
        if std::env::var_os("CARGO_FEATURE_CORDN").is_some() {
            let mut mac_video = cc::Build::new();
            mac_video
                .file("native/video_macos.m")
                .include(third_party.join("libyuv/include"))
                .flag("-Wno-deprecated-declarations")
                .warnings(true);
            mac_video.compile("hushroom_video_macos");
            println!("cargo:rustc-link-lib=framework=AVFoundation");
            println!("cargo:rustc-link-lib=framework=CoreMedia");
            println!("cargo:rustc-link-lib=framework=CoreVideo");
        }
    }
    // Cordn plays video files in process; the decoder is video.c, against
    // the FFmpeg, libvpx, dav1d and libyuv in the libwebrtc archive.
    // Android's libwebrtc archive omits FFmpeg, so video_android.c drives
    // MediaExtractor and MediaCodec from the NDK instead.
    if std::env::var_os("CARGO_FEATURE_CORDN").is_some() {
        if target_os == "android" {
            let mut video = cc::Build::new();
            video
                .file("native/video_android.c")
                .include(third_party.join("libyuv/include"))
                .warnings(true);
            use_clang_cl(&mut video);
            video.compile("hushroom_video_android");
            println!("cargo:rustc-link-lib=mediandk");
            println!("cargo:rustc-link-lib=m");
        } else if target_os != "ios" {
            // iOS's libwebrtc archive omits FFmpeg like Android's, so there
            // is no ffmpeg for video.c to link; video_macos.m covers iOS.
            let os = match target_os.as_str() {
                "windows" => "win",
                "macos" => "mac",
                _ => "linux",
            };
            let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
                Ok("aarch64") => "arm64",
                _ => "x64",
            };
            let mut video = cc::Build::new();
            video
                .file("native/video.c")
                .include(third_party.join("libvpx/source/libvpx"))
                .include(third_party.join("ffmpeg"))
                .include(third_party.join("dav1d/libdav1d/include"))
                .include(third_party.join("libyuv/include"))
                // FFmpeg's configuration for the Chrome build libwebrtc uses.
                .include(third_party.join(format!("ffmpeg/chromium/config/Chrome/{os}/{arch}")))
                .warnings(true);
            use_clang_cl(&mut video);
            video.compile("hushroom_video");
        }
    }
}

#[cfg(feature = "voice")]
// camera.cc uses Clang-only warning flags, which cl.exe rejects. Switch only
// cc's own MSVC default to clang-cl; a person's compiler choice wins.
fn use_clang_cl(build: &mut cc::Build) {
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") || has_explicit_compiler() {
        return;
    }
    if build.get_compiler().is_like_clang() {
        return;
    }
    let clang_cl = find_clang_cl().unwrap_or_else(|| {
        panic!(
            "this MSVC build needs clang-cl; install LLVM for Windows and add its bin directory to PATH, or install Visual Studio's C++ Clang tools for Windows component"
        )
    });
    build.compiler(clang_cl);
}

#[cfg(feature = "voice")]
fn has_explicit_compiler() -> bool {
    if env::var_os("CC").is_some() || env::var_os("CXX").is_some() {
        return true;
    }
    let Ok(target) = env::var("TARGET") else {
        return false;
    };
    let underscored_target = target.replace('-', "_");
    ["CC", "CXX"].iter().any(|variable| {
        env::var_os(format!("{variable}_{target}")).is_some()
            || env::var_os(format!("{variable}_{underscored_target}")).is_some()
    })
}

#[cfg(feature = "voice")]
fn find_clang_cl() -> Option<PathBuf> {
    let is_usable = |path: &PathBuf| {
        path.is_file()
            && !path
                .to_string_lossy()
                .to_ascii_lowercase()
                .contains("swift\\toolchains")
    };
    env::var_os("PATH")
        .and_then(|path| {
            env::split_paths(&path)
                .map(|folder| folder.join("clang-cl.exe"))
                .find(is_usable)
        })
        .or_else(|| {
            env::var_os("USERPROFILE")
                .map(|home| PathBuf::from(home).join("scoop/apps/llvm/current/bin/clang-cl.exe"))
                .filter(is_usable)
        })
        .or_else(|| {
            env::var_os("VCINSTALLDIR")
                .map(|vc| PathBuf::from(vc).join("Tools/Llvm/x64/bin/clang-cl.exe"))
                .filter(is_usable)
        })
        .or_else(|| {
            let vswhere = PathBuf::from(env::var_os("ProgramFiles(x86)")?)
                .join("Microsoft Visual Studio/Installer/vswhere.exe");
            let output = Command::new(vswhere)
                .args([
                    "-latest",
                    "-products",
                    "*",
                    "-find",
                    r"**\Llvm\**\clang-cl.exe",
                ])
                .output()
                .ok()?;
            if !output.status.success() {
                return None;
            }
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .map(|line| PathBuf::from(line.trim()))
                .find(is_usable)
        })
        .or_else(|| {
            env::var_os("ProgramFiles")
                .map(|folder| PathBuf::from(folder).join("LLVM/bin/clang-cl.exe"))
                .filter(is_usable)
        })
}
