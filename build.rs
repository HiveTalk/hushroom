//! Gives the Windows executable its icon: compiles packaging/windows/hushroom.rc
//! with the available resource compiler and links the result, and captures git
//! build metadata for Settings -> About and `--version`.

use std::{
    env, fs,
    path::PathBuf,
    process::Command,
};

fn main() {
    println!("cargo:rerun-if-changed=packaging/windows");
    build_info();
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_icon();
    }
    // webrtc-sys asks for -ObjC so ld64 loads libwebrtc.a's Objective-C
    // classes and categories (NSString+StdString among them), but its
    // rustc-link-arg stops at the hushroom-core rlib and never reaches this
    // binary's link; without it the app crashes on launch looking up
    // +[NSString stringForAbslStringView:]. Re-emit it here, where it does.
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-Wl,-ObjC");
    }
}

/// Captures git commit and commit date for build_info and `--version`.
fn build_info() {
    println!("cargo:rerun-if-env-changed=HUSHROOM_COMMIT");
    println!("cargo:rerun-if-env-changed=HUSHROOM_COMMIT_DATE");
    println!("cargo:rerun-if-env-changed=HUSHROOM_RELEASE");
    println!("cargo:rerun-if-env-changed=YAPFAST_COMMIT");
    println!("cargo:rerun-if-env-changed=YAPFAST_COMMIT_DATE");
    println!("cargo:rerun-if-env-changed=YAPFAST_RELEASE");
    let checkout = git(&["rev-parse", "--show-prefix"]).is_some_and(|prefix| prefix.is_empty());
    if checkout {
        for path in ["HEAD", "logs/HEAD"] {
            if let Some(path) = git(&["rev-parse", "--git-path", path]).map(PathBuf::from)
                && path.exists()
            {
                println!("cargo:rerun-if-changed={}", path.display());
            }
        }
    }
    let commit = env::var("HUSHROOM_COMMIT")
        .ok()
        .filter(|commit| !commit.is_empty())
        .or_else(|| env::var("YAPFAST_COMMIT").ok().filter(|commit| !commit.is_empty()))
        .or_else(|| git(&["rev-parse", "HEAD"]).filter(|_| checkout));
    let date = env::var("HUSHROOM_COMMIT_DATE")
        .ok()
        .filter(|date| !date.is_empty())
        .or_else(|| {
            env::var("YAPFAST_COMMIT_DATE")
                .ok()
                .filter(|date| !date.is_empty())
        })
        .or_else(|| {
            Command::new("git")
                .args(["log", "-1", "--date=format-local:%Y-%m-%d", "--format=%cd"])
                .env("TZ", "UTC")
                .output()
                .ok()
                .filter(|output| checkout && output.status.success())
                .and_then(|output| String::from_utf8(output.stdout).ok())
                .map(|date| date.trim().to_owned())
        });
    if let Some(commit) = commit.filter(|commit| !commit.is_empty()) {
        println!("cargo:rustc-env=HUSHROOM_BUILD_COMMIT={commit}");
    }
    if let Some(date) = date.filter(|date| !date.is_empty()) {
        println!("cargo:rustc-env=HUSHROOM_BUILD_DATE={date}");
    }
    if env::var_os("HUSHROOM_RELEASE").is_some_and(|release| !release.is_empty())
        || env::var_os("YAPFAST_RELEASE").is_some_and(|release| !release.is_empty())
    {
        println!("cargo:rustc-env=HUSHROOM_BUILD_RELEASE=1");
    }
}

fn git(arguments: &[&str]) -> Option<String> {
    let output = Command::new("git").args(arguments).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    Some(text.trim().to_owned())
}

fn windows_icon() {
    let resources = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("hushroom.res");
    let status = match Command::new("llvm-rc")
        .current_dir("packaging/windows")
        .args(["-no-preprocess", "-FO"])
        .arg(&resources)
        .arg("hushroom.rc")
        .status()
    {
        Ok(status) => status,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let rc = find_windows_rc().unwrap_or_else(|| {
                panic!("could not find llvm-rc or the Windows SDK's rc.exe; install LLVM for Windows and add its bin directory to PATH")
            });
            Command::new(rc)
                .current_dir("packaging/windows")
                .args(["/fo"])
                .arg(&resources)
                .arg("hushroom.rc")
                .status()
                .unwrap_or_else(|error| panic!("could not run the Windows SDK's rc.exe: {error}"))
        }
        Err(error) => panic!("could not run llvm-rc: {error}"),
    };
    assert!(
        status.success(),
        "resource compiler could not compile hushroom.rc"
    );
    println!("cargo:rustc-link-arg-bins={}", resources.display());
}

fn find_windows_rc() -> Option<PathBuf> {
    if let Some(vswhere) = env::var_os("ProgramFiles(x86)")
        .map(|folder| PathBuf::from(folder).join("Microsoft Visual Studio/Installer/vswhere.exe"))
        && let Ok(output) = Command::new(vswhere)
            .args([
                "-latest",
                "-products",
                "*",
                "-find",
                r"**\Windows Kits\10\bin\*\x64\rc.exe",
            ])
            .output()
        && output.status.success()
        && let Some(path) = String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(|line| PathBuf::from(line.trim()))
            .find(|path| path.is_file())
    {
        return Some(path);
    }
    let mut roots = Vec::new();
    if let Some(sdk) = env::var_os("WindowsSdkDir") {
        roots.push(PathBuf::from(sdk).join("bin"));
    }
    for variable in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(folder) = env::var_os(variable) {
            roots.push(PathBuf::from(folder).join("Windows Kits/10/bin"));
        }
    }
    let mut versions = roots
        .iter()
        .filter_map(|root| fs::read_dir(root).ok())
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect::<Vec<_>>();
    versions.sort();
    versions.reverse();
    versions
        .into_iter()
        .map(|version| version.join("x64/rc.exe"))
        .find(|path| path.is_file())
}
