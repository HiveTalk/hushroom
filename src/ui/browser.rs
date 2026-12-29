//! Opens web pages in the browser people chose.

/// Opens `page` in the default browser, and logs why if it couldn't.
///
/// Only a web page is opened. What comes here is often somebody else's: a
/// link in a message, the page a remote signer asks to have opened, a link
/// Hushroom was started with. The system would hand any other kind of
/// address to whatever program takes it, a local file included, so anything
/// that is not `http` or `https` with a plain host is refused. The address is
/// kept out of the log.
pub(super) fn open(page: &str) {
    if !hushroom_core::links::openable(page) {
        return tracing::warn!("did not open a link that is not a plain web address");
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        if let Err(error) = crate::platform_hooks::open_url(page) {
            tracing::warn!(%error, "could not open a page in the Android browser");
        }
        return;
    }
    #[cfg(all(unix, not(any(target_os = "macos", target_os = "android", target_os = "ios"))))]
    match xdg_open(page) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return tracing::warn!(%error, "could not open a page in the browser"),
        Ok(()) => return,
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    if let Err(error) = webbrowser::open(page) {
        tracing::warn!(%error, "could not open a page in the browser");
    }
}

/// Shows `folder` in the system's file manager, and logs why if it couldn't.
pub(super) fn open_folder(folder: &std::path::Path) {
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = folder;
        tracing::info!("opening data folders in a file manager is not supported on Android");
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        #[cfg(target_os = "macos")]
        let opened = detached("open", folder);
        #[cfg(windows)]
        let opened = detached("explorer", folder);
        #[cfg(all(unix, not(target_os = "macos")))]
        let opened = xdg_open(&folder.to_string_lossy());
        if let Err(error) = opened {
            tracing::warn!(%error, "could not open a folder");
        }
    }
}

/// Starts `program` on `path`, given as one argument so its spaces stay in
/// it, and leaves it running.
#[cfg(any(target_os = "macos", windows))]
fn detached(program: &str, path: &std::path::Path) -> std::io::Result<()> {
    use std::process::{Command, Stdio};
    Command::new(program)
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
}

/// Starts `xdg-open` without `LD_LIBRARY_PATH`: the libraries Hushroom was
/// started to find, as from its development shell or a Nix wrapper, are
/// other versions than the browser's, and Firefox exits at once on them.
/// A thread waits for `xdg-open`, which waits for a browser that wasn't
/// running yet, so a failure shows in the log.
#[cfg(all(unix, not(any(target_os = "macos", target_os = "android", target_os = "ios"))))]
fn xdg_open(page: &str) -> std::io::Result<()> {
    use std::process::{Command, Stdio};
    let mut child = Command::new("xdg-open")
        .arg(page)
        .env_remove("LD_LIBRARY_PATH")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::Builder::new()
        .name("xdg-open".into())
        .spawn(move || match child.wait() {
            Ok(status) if !status.success() => {
                tracing::warn!(%status, "the browser did not open a page");
            }
            Err(error) => tracing::warn!(%error, "could not wait for the browser"),
            Ok(_) => {}
        })?;
    Ok(())
}
