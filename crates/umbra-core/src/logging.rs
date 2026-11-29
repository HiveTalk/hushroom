use std::{fs::File, io::Write, path::Path, process::Stdio, sync::OnceLock};

use tracing_subscriber::{filter::LevelFilter, filter::Targets, prelude::*};

pub fn init() {
    // Several tests in one process may call this; the first subscriber stays.
    let _ = tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().with_filter(filter()))
        .try_init();
}

/// Logs to standard error, for a worker whose standard output is for Yapfast.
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
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|file| {
            if file.metadata()?.len() > LOG_FILE_SIZE {
                file.set_len(0)?;
            }
            Ok(file)
        });
    let Ok(file) = file else {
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

/// Where a worker Yapfast starts writes its logs: Yapfast's log file, or Yapfast's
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
// while still capturing dependency `ERROR` diagnostics in `umbra.log`.
// `UMBRA_LOG=debug` (or `UMBRA_LOG=calls`, or legacy `YAPFAST_LOG=...`) enables
// richer Umbra + LiveKit/RTC room diagnostics safely without exposing keys or tokens.
fn filter() -> Targets {
    let raw = std::env::var("UMBRA_LOG")
        .or_else(|_| std::env::var("YAPFAST_LOG"))
        .unwrap_or_default();
    filter_for(raw.trim())
}

fn filter_for(mode: &str) -> Targets {
    let mode = mode.to_ascii_lowercase();
    let targets = Targets::new().with_default(LevelFilter::ERROR);
    match mode.as_str() {
        "debug" => targets
            .with_target("umbra", LevelFilter::DEBUG)
            .with_target("yapfast", LevelFilter::DEBUG)
            .with_target("umbra_core", LevelFilter::DEBUG)
            .with_target("umbra_staircase", LevelFilter::DEBUG)
            .with_target("livekit::room", LevelFilter::WARN)
            .with_target("livekit::rtc_engine", LevelFilter::WARN),
        "calls" => targets
            .with_target("umbra", LevelFilter::INFO)
            .with_target("yapfast", LevelFilter::INFO)
            .with_target("umbra_core", LevelFilter::INFO)
            .with_target("umbra_core::staircase_voice", LevelFilter::DEBUG)
            .with_target("umbra_core::staircase_chat", LevelFilter::DEBUG)
            .with_target("umbra_staircase", LevelFilter::DEBUG)
            .with_target("livekit::room", LevelFilter::WARN)
            .with_target("livekit::rtc_engine", LevelFilter::WARN),
        _ => targets
            .with_target("umbra", LevelFilter::INFO)
            .with_target("yapfast", LevelFilter::INFO)
            .with_target("umbra_core", LevelFilter::INFO)
            .with_target("umbra_staircase", LevelFilter::INFO),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_captures_umbra_targets_and_dependency_errors() {
        let targets = filter_for("");
        assert!(targets.would_enable("umbra", &tracing::Level::INFO));
        assert!(targets.would_enable("umbra_core", &tracing::Level::INFO));
        assert!(targets.would_enable("umbra_staircase", &tracing::Level::INFO));
        assert!(!targets.would_enable("reqwest", &tracing::Level::INFO));
        assert!(targets.would_enable("reqwest", &tracing::Level::ERROR));
    }

    #[test]
    fn filter_presets_enable_livekit_warnings_for_calls_and_debug() {
        let calls = filter_for("calls");
        assert!(calls.would_enable("umbra_core::staircase_voice", &tracing::Level::DEBUG));
        assert!(calls.would_enable("umbra_staircase", &tracing::Level::DEBUG));
        assert!(calls.would_enable("livekit::room", &tracing::Level::WARN));
        assert!(!calls.would_enable("livekit::room", &tracing::Level::DEBUG));
        assert!(!calls.would_enable("reqwest", &tracing::Level::WARN));

        let debug = filter_for("debug");
        assert!(debug.would_enable("umbra", &tracing::Level::DEBUG));
        assert!(debug.would_enable("umbra_core", &tracing::Level::DEBUG));
        assert!(debug.would_enable("livekit::rtc_engine", &tracing::Level::WARN));
    }
}
