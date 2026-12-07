use std::{fs::File, io::Write, path::Path, process::Stdio, sync::OnceLock};

use tracing_subscriber::{filter::LevelFilter, filter::Targets, prelude::*};

pub fn init() {
    // Several tests in one process may call this; the first subscriber stays.
    let _ = tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().with_filter(filter()))
        .try_init();
}

/// Logs to standard error, for a worker whose standard output is for Hushroom.
pub fn init_to_stderr() {
    let _ = tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(std::io::stderr)
                .with_filter(filter()),
        )
        .try_init();
}

/// Logs to `path`, for desktop runs without an attached console. Each start adds
/// to it; one past [`LOG_FILE_SIZE`] starts over. Falls back to standard output
/// when the file won't open.
pub fn init_to_file(path: &Path) {
    init_desktop(path, false);
}

/// Opens (or rotates) `path` for persistent desktop diagnostics and optionally
/// mirrors logs to stderr when launched from a console/script.
pub fn init_desktop(path: &Path, mirror_stderr: bool) {
    if let Some(directory) = path.parent() {
        let _ = std::fs::create_dir_all(directory);
    }
    let Ok(file) = open_log(path) else {
        return init();
    };
    let writer = file.try_clone().map(std::sync::Mutex::new);
    let _ = LOG_FILE.set(file);
    let Ok(writer) = writer else {
        return init();
    };
    let file_layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(writer)
        .with_filter(filter());
    if mirror_stderr {
        let stderr_layer = tracing_subscriber::fmt::layer()
            .with_writer(std::io::stderr)
            .with_filter(filter());
        let _ = tracing_subscriber::registry()
            .with(file_layer)
            .with(stderr_layer)
            .try_init();
    } else {
        let _ = tracing_subscriber::registry().with(file_layer).try_init();
    }
}

/// Opens the log at `path` to add to it, making it if it is not there and
/// emptying one past [`LOG_FILE_SIZE`]. A new one is for its owner alone: its
/// lines name conversations and the people in them.
fn open_log(path: &Path) -> std::io::Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(path)?;
    if file.metadata()?.len() > LOG_FILE_SIZE {
        // Through a handle of its own: Windows refuses to shorten a file
        // through one that was opened only to add to it.
        File::options().write(true).truncate(true).open(path)?;
    }
    Ok(file)
}

/// Where a worker Hushroom starts writes its logs: Hushroom's log file, or Hushroom's
/// own standard error.
pub fn for_worker() -> Stdio {
    LOG_FILE
        .get()
        .and_then(|file| file.try_clone().ok())
        .map_or_else(Stdio::inherit, Stdio::from)
}

/// Writes a crash/panic banner directly to the active log file and syncs it to
/// disk, bypassing `tracing_subscriber` in case a panic unwinds mid-log.
pub fn write_crash_line(message: &str) {
    if let Some(mut file) = LOG_FILE.get() {
        let _ = file.write_all(message.as_bytes());
        let _ = file.sync_all();
    }
}

/// Flushes the log file if file logging is active (e.g., right before abort/panic exit).
pub fn flush() {
    if let Some(file) = LOG_FILE.get() {
        let _ = file.sync_all();
    }
}

static LOG_FILE: OnceLock<File> = OnceLock::new();

const LOG_FILE_SIZE: u64 = 4 << 20;

// Dependency debug logs can contain tokens or message content. Keep them off,
// while still capturing dependency `ERROR` diagnostics in `hushroom.log`.
// `HUSHROOM_LOG=debug` (or `HUSHROOM_LOG=calls`, or legacy `YAPFAST_LOG=...`) enables
// richer Hushroom + LiveKit/RTC room diagnostics safely without exposing keys or tokens.
fn filter() -> Targets {
    let raw = std::env::var("HUSHROOM_LOG")
        .or_else(|_| std::env::var("YAPFAST_LOG"))
        .unwrap_or_default();
    filter_for(raw.trim())
}

fn filter_for(mode: &str) -> Targets {
    let mode = mode.to_ascii_lowercase();
    let targets = Targets::new().with_default(LevelFilter::ERROR);
    match mode.as_str() {
        "debug" => targets
            .with_target("hushroom", LevelFilter::DEBUG)
            .with_target("hushroom_core", LevelFilter::DEBUG)
            .with_target("hushroom_cordn", LevelFilter::DEBUG)
            .with_target("livekit::room", LevelFilter::WARN)
            .with_target("livekit::rtc_engine", LevelFilter::WARN),
        "calls" => targets
            .with_target("hushroom", LevelFilter::INFO)
            .with_target("hushroom_core", LevelFilter::INFO)
            .with_target("hushroom_core::cordn_voice", LevelFilter::DEBUG)
            .with_target("hushroom_core::cordn_chat", LevelFilter::DEBUG)
            .with_target("hushroom_cordn", LevelFilter::DEBUG)
            .with_target("livekit::room", LevelFilter::WARN)
            .with_target("livekit::rtc_engine", LevelFilter::WARN),
        _ => targets
            .with_target("hushroom", LevelFilter::INFO)
            .with_target("hushroom_core", LevelFilter::INFO)
            .with_target("hushroom_cordn", LevelFilter::INFO),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_captures_hushroom_targets_and_dependency_errors() {
        let targets = filter_for("");
        assert!(targets.would_enable("hushroom", &tracing::Level::INFO));
        assert!(targets.would_enable("hushroom_core", &tracing::Level::INFO));
        assert!(targets.would_enable("hushroom_cordn", &tracing::Level::INFO));
        assert!(!targets.would_enable("reqwest", &tracing::Level::INFO));
        assert!(targets.would_enable("reqwest", &tracing::Level::ERROR));
    }

    #[test]
    fn filter_presets_enable_livekit_warnings_for_calls_and_debug() {
        let calls = filter_for("calls");
        assert!(calls.would_enable("hushroom_core::cordn_voice", &tracing::Level::DEBUG));
        assert!(calls.would_enable("hushroom_cordn", &tracing::Level::DEBUG));
        assert!(calls.would_enable("livekit::room", &tracing::Level::WARN));
        assert!(!calls.would_enable("livekit::room", &tracing::Level::DEBUG));
        assert!(!calls.would_enable("reqwest", &tracing::Level::WARN));

        let debug = filter_for("debug");
        assert!(debug.would_enable("hushroom", &tracing::Level::DEBUG));
        assert!(debug.would_enable("hushroom_core", &tracing::Level::DEBUG));
        assert!(debug.would_enable("livekit::rtc_engine", &tracing::Level::WARN));
    }

    #[test]
    fn the_log_is_added_to_until_it_is_too_long_and_is_its_owners_alone() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("hushroom.log");

        open_log(&path).unwrap().write_all(b"first start\n").unwrap();
        open_log(&path).unwrap().write_all(b"second start\n").unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "first start\nsecond start\n",
            "a start adds to what the last one wrote"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "nobody else on the machine reads it");
        }

        // One byte past the most it keeps: the next start begins again.
        let long = File::options().write(true).open(&path).unwrap();
        long.set_len(LOG_FILE_SIZE + 1).unwrap();
        open_log(&path).unwrap().write_all(b"third start\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "third start\n");

        // At the most, it is kept.
        File::options().write(true).open(&path).unwrap().set_len(LOG_FILE_SIZE).unwrap();
        open_log(&path).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), LOG_FILE_SIZE);
    }
}
