// Matrix sync's encrypted-event futures exceed rustc's default trait depth.
#![recursion_limit = "256"]
// Opened from Explorer, Hushroom opens no console window beside its own; see
// `has_console`.
#![cfg_attr(all(windows, feature = "desktop"), windows_subsystem = "windows")]

#[cfg(feature = "desktop")]
pub extern crate kit as anthos_kit;

#[cfg(feature = "desktop")]
mod autostart;
mod build_info;
#[cfg(feature = "desktop")]
mod copy;
#[cfg(all(feature = "desktop", target_os = "linux"))]
mod desktop_entry;
#[cfg(feature = "desktop")]
mod gif_search;
#[cfg(feature = "desktop")]
mod graphics;
#[cfg(feature = "desktop")]
mod icon;
#[cfg(feature = "desktop")]
mod instance;
#[cfg(feature = "desktop")]
mod keybinds;
#[cfg(all(feature = "desktop", feature = "cordn"))]
mod keychain;
#[cfg(feature = "desktop")]
mod notify;
#[cfg(feature = "desktop")]
mod paste;
#[cfg(feature = "desktop")]
mod platform_hooks;
#[cfg(feature = "desktop")]
mod protocol;
#[cfg(feature = "desktop")]
mod tray;
#[cfg(feature = "desktop")]
mod ui;
#[cfg(feature = "desktop")]
mod update;

use anyhow::{Context, Result, bail};
use hushroom_core::{cli, logging, runtime::BackgroundRuntime};

/// glibc maps a block of 128 KiB or more on its own and unmaps it when freed,
/// but each such free raises that threshold to the block's size, up to 32 MiB:
/// after the first decoded picture, every later one stayed in the heap. With a
/// fixed threshold and glibc's own count of arenas, Hushroom held 9.3 MiB less in
/// a call than with two arenas, and 5.1 MiB less after it; see
/// docs/measurements/README.md. The environment's own setting wins.
fn fix_mmap_threshold() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    if std::env::var_os("MALLOC_MMAP_THRESHOLD_").is_none()
        && !std::env::var("GLIBC_TUNABLES")
            .is_ok_and(|tunables| tunables.contains("glibc.malloc.mmap_threshold"))
    {
        const M_MMAP_THRESHOLD: std::ffi::c_int = -3;
        unsafe extern "C" {
            fn mallopt(parameter: std::ffi::c_int, value: std::ffi::c_int) -> std::ffi::c_int;
        }
        // SAFETY: this runs first in main, before Hushroom starts any other thread.
        unsafe { mallopt(M_MMAP_THRESHOLD, 128 * 1024) };
    }
}

fn main() -> Result<()> {
    fix_mmap_threshold();
    let mut arguments: Vec<_> = std::env::args().skip(1).collect();
    // First, so nothing a desktop handed over with the link is read as an option.
    let handed = handed_link(&mut arguments);
    let renderer = renderer_argument(&mut arguments)?;
    let background = flag_argument(&mut arguments, "--background");
    let mut links: Vec<String> = handed.clone().ok().flatten().into_iter().collect();
    links.extend(link_arguments(&mut arguments));
    if links.len() > 1 {
        bail!("specify one link");
    }

    let gui_session = !is_cli_subcommand(&arguments);
    // On every system: started from the Dock or a launcher, Hushroom's output
    // goes nowhere, and a crash there would leave nothing to read.
    #[cfg(feature = "desktop")]
    match data_directory(&arguments) {
        Some(directory) if gui_session => {
            logging::init_desktop(&directory.join("hushroom.log"), has_console());
        }
        _ => logging::init(),
    }
    #[cfg(not(feature = "desktop"))]
    logging::init();
    install_panic_logging_hook();
    if gui_session {
        tracing::info!(build = %build_info::current().summary(), "starting Hushroom desktop");
    }
    if let Err(refused) = handed {
        tracing::warn!(
            refused,
            "a handed link came as several arguments; starting without it"
        );
    }
    let open_link = links.pop().and_then(|link| {
        let written = written_link(&link);
        if written.is_none() {
            tracing::info!("Hushroom has no place for the link it was handed; starting without it");
        }
        written
    });
    hushroom_core::init_tls()?;

    let runtime = BackgroundRuntime::new().context("could not start background workers")?;
    let start = Start {
        renderer,
        background,
        arguments: &arguments,
        open_link,
    };
    match arguments.as_slice() {
        [] => launch(runtime, hushroom_core::default_directory()?, false, start),
        [argument] if argument == "--preview" => {
            launch(runtime, hushroom_core::default_directory()?, true, start)
        }
        [argument, path] if argument == "--data-dir" => launch(runtime, path.into(), false, start),
        [preview, argument, path] if preview == "--preview" && argument == "--data-dir" => {
            launch(runtime, path.into(), true, start)
        }
        #[cfg(feature = "desktop")]
        [argument] if argument == RELEASE_DISCORD_LINKS => {
            protocol::set_discord_enabled(&hushroom_core::default_directory()?, false)
                .context("could not give Discord links back")
        }
        [argument] if argument == "--smoke-test" => {
            runtime.block_on(runtime.spawn(hushroom_core::check_build()))?;
            println!(
                "Hushroom {}: Tokio{} build check passed.",
                env!("CARGO_PKG_VERSION"),
                match (cfg!(feature = "cordn"), cfg!(feature = "voice")) {
                    (true, true) => ", Cordn (MLS), LiveKit",
                    (true, false) => ", Cordn (MLS)",
                    (false, true) => ", LiveKit",
                    (false, false) => "",
                },
            );
            Ok(())
        }
        [argument] if argument == "--audio-devices" => cli::audio_devices(),
        [argument] if argument == "--version" || argument == "-V" => {
            println!("{}", build_info::current().summary());
            Ok(())
        }
        [argument] if argument == "--help" || argument == "-h" => {
            println!(
                "Usage: hushroom [--preview] [--data-dir PATH] [--renderer gpu|software] [--background] [LINK]\n       hushroom [--smoke-test | --audio-devices | --version | --help]\n\nWithout arguments, opens Hushroom and signs in to the identity saved on this device.\n--background is what starting at sign-in passes: if Hushroom already runs, nothing more happens.\nLINK opens a Cordn link (cordn1..., nostr:, hushroom://, cordn: or a Cordn web link) in Hushroom.\n--preview opens local sample conversations without connecting to the network.\n--smoke-test checks the linked stack without signing in or opening audio devices.\n--version prints which build this is: its version, whether it is a stable release, a nightly or a development build, and its commit.\n--audio-devices lists native audio devices and cameras without recording."
            );
            Ok(())
        }
        _ => bail!("unknown argument; run hushroom --help"),
    }
}

/// Returns true when the process is invoked for a short-lived CLI subcommand rather than the GUI app.
fn is_cli_subcommand(arguments: &[String]) -> bool {
    let Some(first) = arguments.first().map(String::as_str) else {
        return false;
    };
    matches!(
        first,
        "--help"
            | "-h"
            | "--version"
            | "-V"
            | "--smoke-test"
            | "--audio-devices"
            | "--release-discord-links"
    )
}

/// Logs panic payloads, source locations, and backtraces directly to `hushroom.log`
/// and `tracing::error!` so desktop crashes always leave diagnostics on disk.
fn install_panic_logging_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "<unknown>".to_owned());
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_owned()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "Box<dyn Any>".to_owned()
        };
        let bt = std::backtrace::Backtrace::force_capture();
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let banner =
            format!("\n=== HUSHROOM PANIC (unix={ts}) at {location}: {payload} ===\n{bt}\n");
        hushroom_core::logging::write_crash_line(&banner);
        tracing::error!(%location, %payload, "hushroom panicked:\n{bt}");
        hushroom_core::logging::flush();
        default_hook(info);
    }));
}

/// Whether Hushroom's output reaches someone: a file or pipe it was given, or
/// the console it was started from, which it joins. A Windows program
/// without a console of its own gets neither when opened from Explorer.
#[cfg(all(windows, feature = "desktop"))]
fn has_console() -> bool {
    use windows_sys::Win32::{
        Foundation::INVALID_HANDLE_VALUE,
        System::Console::{ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE},
    };
    // SAFETY: neither call takes a pointer; Hushroom's other threads haven't started.
    unsafe {
        let output = GetStdHandle(STD_OUTPUT_HANDLE);
        (!output.is_null() && output != INVALID_HANDLE_VALUE)
            || AttachConsole(ATTACH_PARENT_PROCESS) != 0
    }
}

/// Elsewhere the output goes where whoever started Hushroom pointed it: a
/// terminal, a file, the session's journal, or nowhere from the Dock. Writing
/// it as well as the log file loses nothing.
#[cfg(all(not(windows), feature = "desktop"))]
fn has_console() -> bool {
    true
}

/// The folder Hushroom keeps its files in, which holds the log.
#[cfg(feature = "desktop")]
fn data_directory(arguments: &[String]) -> Option<std::path::PathBuf> {
    match arguments
        .iter()
        .position(|argument| argument == "--data-dir")
    {
        Some(index) => arguments.get(index + 1).map(Into::into),
        None => hushroom_core::default_directory().ok(),
    }
}

/// Set only for a process that replaces a failed GPU start.
#[cfg(feature = "desktop")]
const GPU_FALLBACK_REASON: &str = "HUSHROOM_GPU_FALLBACK_REASON";

/// How Hushroom starts its window, besides its folder and the preview.
#[cfg_attr(not(feature = "desktop"), allow(dead_code))]
struct Start<'a> {
    renderer: Option<&'static str>,
    background: bool,
    /// What a restart starts with: the arguments without `--renderer`,
    /// `--background` or a link.
    arguments: &'a [String],
    /// A link handed to this start, as one word.
    open_link: Option<String>,
}

#[cfg(feature = "desktop")]
fn launch(
    runtime: BackgroundRuntime,
    root: std::path::PathBuf,
    preview: bool,
    start: Start<'_>,
) -> Result<()> {
    let renderer = start.renderer.map(|renderer| match renderer {
        "gpu" => graphics::Renderer::Gpu,
        _ => graphics::Renderer::Software,
    });
    let fallback = std::env::var(GPU_FALLBACK_REASON).ok();
    match ui::run(
        runtime,
        root,
        preview,
        renderer,
        fallback,
        start.background,
        start.open_link.clone(),
    )? {
        ui::Exit::Closed => Ok(()),
        // The GPU failed before anything opened the link: the next start does.
        ui::Exit::UseSoftware(reason) => {
            relaunch(start.arguments, Some(&reason), start.open_link.as_deref())
        }
        ui::Exit::Restart => relaunch(start.arguments, None, None),
        ui::Exit::Update(prepared) => finish_update(prepared, start.arguments),
    }
}

/// Starts the program an update put in place. An AppImage is replaced already,
/// so its new file starts; an installer runs once this process is gone, and
/// starts the program again itself. If it can't run, the old program starts
/// again, which is what the update promised on failure.
#[cfg(feature = "desktop")]
fn finish_update(prepared: update::install::Prepared, arguments: &[String]) -> Result<()> {
    use update::install::Prepared;
    match prepared {
        Prepared::Replaced(program) => relaunch_program(&program, arguments, None, None),
        Prepared::Installer { installer, program } => {
            match update::install::run_installer(&installer, &program, arguments) {
                Ok(()) => Ok(()),
                Err(error) => {
                    tracing::error!(%error, "could not run the installer; starting the old version");
                    relaunch(arguments, None, None)
                }
            }
        }
    }
}

/// The window system allows one renderer per process, so a failed GPU start,
/// or a changed renderer setting, continues in a new process after this one
/// released its session and runtime. `arguments` no longer hold `--renderer`,
/// so a restart follows the setting, nor `--background`: the window shows.
#[cfg(feature = "desktop")]
fn relaunch(arguments: &[String], gpu_failure: Option<&str>, link: Option<&str>) -> Result<()> {
    let program = std::env::current_exe().context("could not find Hushroom to restart it")?;
    relaunch_program(&program, arguments, gpu_failure, link)
}

/// [`relaunch`] with another file, such as the AppImage an update replaced the
/// running one with, whose old path inside its mount is gone.
#[cfg(feature = "desktop")]
fn relaunch_program(
    program: &std::path::Path,
    arguments: &[String],
    gpu_failure: Option<&str>,
    link: Option<&str>,
) -> Result<()> {
    let mut command = std::process::Command::new(program);
    command.args(arguments);
    match gpu_failure {
        Some(reason) => command
            .args(["--renderer", "software"])
            .env(GPU_FALLBACK_REASON, reason),
        None => command.env_remove(GPU_FALLBACK_REASON),
    };
    // Last, as nothing after it is read.
    if let Some(link) = link {
        command.args([OPEN_LINK, link]);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(command.exec()).context("could not restart Hushroom")
    }
    #[cfg(not(unix))]
    {
        // Waiting for the replacement would keep this process and its stopped
        // window alive until the new client closes.
        command.spawn().context("could not restart Hushroom")?;
        std::process::exit(0);
    }
}

#[cfg(not(feature = "desktop"))]
fn launch(_: BackgroundRuntime, _: std::path::PathBuf, _: bool, _: Start<'_>) -> Result<()> {
    bail!(
        "this build has no desktop UI; run --help for headless commands or rebuild with default features"
    )
}

/// Whether `flag` was given, taking it out of `arguments`.
fn flag_argument(arguments: &mut Vec<String>, flag: &str) -> bool {
    let before = arguments.len();
    arguments.retain(|argument| argument != flag);
    arguments.len() != before
}

/// Comes before the link a desktop hands Hushroom, as its registrations
/// write it: `yapfast --open-link LINK`.
const OPEN_LINK: &str = "--open-link";

/// Gives `discord:` back to the app that had it; the uninstaller runs it.
#[cfg(feature = "desktop")]
const RELEASE_DISCORD_LINKS: &str = "--release-discord-links";

/// The link after `--open-link`, taking both, and anything after them, out
/// of `arguments`. Windows writes a link into the registered command line
/// as it comes, so one holding a quote splits into more arguments there:
/// none of them is ever read as an option, and with more than one the link
/// goes too, `Err` holding how many were refused. Without a link, as a
/// desktop entry's `%u` is when the menu starts it, there's none.
fn handed_link(arguments: &mut Vec<String>) -> Result<Option<String>, usize> {
    let Some(index) = arguments.iter().position(|argument| argument == OPEN_LINK) else {
        return Ok(None);
    };
    let mut handed = arguments.split_off(index);
    match handed.len() {
        1 => Ok(None),
        2 => Ok(handed.pop()),
        count => Err(count - 1),
    }
}

/// Links given as arguments, taking them out of `arguments`: anything
/// under `discord:`, `hushroom:`, `cordn:`, `yapfast:`, or `nostr:`, bare
/// `cordn1...` links,
/// and web links that [`written_link`] has a place for.
fn link_arguments(arguments: &mut Vec<String>) -> Vec<String> {
    arguments
        .extract_if(.., |argument| {
            argument.split_once(':').is_some_and(|(scheme, _)| {
                scheme.eq_ignore_ascii_case("discord")
                    || scheme.eq_ignore_ascii_case("hushroom")
                    || scheme.eq_ignore_ascii_case("cordn")
                    || scheme.eq_ignore_ascii_case("yapfast")
                    || scheme.eq_ignore_ascii_case("nostr")
            }) || argument.starts_with("cordn1")
                || written_link(argument).is_some()
        })
        .collect()
}

/// A link as one word, when it names a place this Hushroom can open.
fn written_link(link: &str) -> Option<String> {
    if link.starts_with("cordn1")
        || link.starts_with("https://staircase.chat/")
        || link.starts_with("https://cordn.net/")
        || link.starts_with("https://hush.hivetalk.org/")
    {
        return Some(link.to_owned());
    }
    // The app and Nostr schemes, as `link_arguments` reads them.
    if link.split_once(':').is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("nostr")
            || scheme.eq_ignore_ascii_case("hushroom")
            || scheme.eq_ignore_ascii_case("cordn")
    }) {
        return Some(link.to_owned());
    }
    // Any other web link the parser resolves: a checksummed `cordn1` in a
    // `/chat/` path or `#` fragment self-authenticates on any host, so a
    // hush.hivetalk.org or operator site link counts even unlisted.
    #[cfg(feature = "cordn")]
    if (link.starts_with("https://") || link.starts_with("http://"))
        && hushroom_core::cordn::links::parse(link).link.is_some()
    {
        return Some(link.to_owned());
    }
    None
}

/// The renderer `--renderer` asks for; without it, the setting decides.
fn renderer_argument(arguments: &mut Vec<String>) -> Result<Option<&'static str>> {
    let Some(index) = arguments
        .iter()
        .position(|argument| argument == "--renderer")
    else {
        return Ok(None);
    };
    let renderer = match arguments.get(index + 1).map(String::as_str) {
        Some("gpu") => "gpu",
        Some("software") => "software",
        _ => bail!("--renderer requires gpu or software"),
    };
    arguments.drain(index..index + 2);
    if arguments.iter().any(|argument| argument == "--renderer") {
        bail!("specify --renderer once");
    }
    Ok(Some(renderer))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(arguments: &[&str]) -> Vec<String> {
        arguments
            .iter()
            .map(|&argument| argument.to_owned())
            .collect()
    }

    #[test]
    fn a_handed_link_is_never_read_as_an_option() {
        let mut arguments = strings(&["--data-dir", "folder", OPEN_LINK, "--preview"]);
        assert_eq!(handed_link(&mut arguments), Ok(Some("--preview".into())));
        assert_eq!(arguments, ["--data-dir", "folder"]);
        // `discord://-/channels/1/2" --data-dir "\\host\share`, put
        // into `"yapfast.exe" --open-link "%1"` as Windows does.
        let mut arguments = strings(&[
            OPEN_LINK,
            "discord://-/channels/1/2",
            "--data-dir",
            r"\\host\share",
        ]);
        assert_eq!(handed_link(&mut arguments), Err(3));
        assert!(arguments.is_empty());
        let mut arguments = strings(&["--background", OPEN_LINK]);
        assert_eq!(handed_link(&mut arguments), Ok(None));
        assert_eq!(arguments, ["--background"]);
    }

    #[test]
    fn app_scheme_and_site_links_are_written_links() {
        for link in [
            "hushroom://chat/cordn1abc",
            "HUSHROOM://chat/cordn1abc",
            "cordn://chat/cordn1abc",
            "cordn:cordn1abc",
            "hushroom:cordn1abc",
            "https://hush.hivetalk.org/chat/cordn1abc",
        ] {
            assert_eq!(written_link(link).as_deref(), Some(link), "{link}");
        }
        // the schemes a start is handed are taken out of its arguments
        let mut arguments = strings(&[
            "--data-dir",
            "folder",
            "hushroom://chat/cordn1abc",
            "cordn://chat/cordn1abc",
        ]);
        assert_eq!(
            link_arguments(&mut arguments),
            ["hushroom://chat/cordn1abc", "cordn://chat/cordn1abc"]
        );
        assert_eq!(arguments, ["--data-dir", "folder"]);
    }

    #[cfg(feature = "cordn")]
    #[test]
    fn a_web_link_the_parser_resolves_is_a_written_link() {
        let code = hushroom_core::cordn::instance::active()
            .welcome_group_link
            .strip_prefix("https://cordn.net/chat/")
            .expect("the welcome link is a cordn.net chat link");
        // a checksummed cordn1 self-authenticates on any host
        for link in [
            format!("https://mycelium.social/#{code}"),
            format!("https://hush.hivetalk.org/chat/{code}"),
        ] {
            assert!(written_link(&link).is_some(), "{link}");
        }
        // an arbitrary page is not a link this Hushroom opens
        assert!(written_link("https://example.com/").is_none());
        assert!(written_link("https://example.com/chat/cordn1bad").is_none());
    }

    #[test]
    fn every_link_argument_is_taken_out() {
        let mut arguments = strings(&[
            "--data-dir",
            "folder",
            "discord://-/library",
            "YAPFAST://channels/@me",
            "https://example.com/channels/10/11",
        ]);
        assert_eq!(
            link_arguments(&mut arguments),
            ["discord://-/library", "YAPFAST://channels/@me"]
        );
        assert_eq!(
            arguments,
            ["--data-dir", "folder", "https://example.com/channels/10/11"]
        );
        let mut arguments = strings(&["session", "status"]);
        assert!(link_arguments(&mut arguments).is_empty());
        assert_eq!(arguments, ["session", "status"]);
    }

}
