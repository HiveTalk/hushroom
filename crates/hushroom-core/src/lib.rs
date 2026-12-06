//! Hushroom's application state and native network services, independent of the UI.
//! Cordn is the `cordn` Cargo feature.

use anyhow::Context;
/// What a client may use of the Cordn protocol crate directly: parsing and
/// building share links, and the built-in emoji packs. Everything else about
/// an account goes through [`chat`]'s commands and events, so a client never
/// holds the protocol's runtime or store.
#[cfg(feature = "cordn")]
pub mod cordn {
    pub use hushroom_cordn::codec::nip30::{BuiltInPack, Nip30};
    pub use hushroom_cordn::group_ref::GroupRef;
    pub use hushroom_cordn::links;
    pub use hushroom_cordn::nostr::references;
    pub use hushroom_cordn::device_key;
}

pub mod application;
mod audio_io;
pub use audio_io::set_windows_effects;
pub mod backend;
pub mod blocks;
pub mod camera;
pub mod chat;
pub mod cli;
pub mod clock;
pub mod frames;
#[cfg(feature = "cordn")]
pub mod git_links;
pub mod leveling;
pub mod links;
pub mod logging;
pub mod mention;
pub mod meter;
pub mod network;
pub mod noise;
pub mod picture;
pub mod push_to_talk;
pub mod runtime;
pub mod sounds;
pub mod spoiler;
#[cfg(feature = "cordn")]
pub mod cordn_chat;
#[cfg(feature = "cordn")]
mod cordn_voice;
pub mod video;
pub mod video_player;
pub mod voice;
pub mod voice_roster;
pub mod volume;

/// Install the TLS provider before starting the account or calling services.
pub fn init_tls() -> anyhow::Result<()> {
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .map_err(|_| anyhow::anyhow!("could not initialize the TLS provider"))
}

/// Where Hushroom keeps its sessions and local settings unless given --data-dir.
///
/// On the first run, when Hushroom's directory does not yet contain
/// `staircase` or `layout.json`, copies the data of the app this one was
/// forked from: Umbra's local data directory (`chat.umbra/umbra/Umbra`) when
/// it has an account, otherwise Yapfast's (`io.github/yapfast/Yapfast`). The
/// older directory is left as it was.
pub fn default_directory() -> anyhow::Result<std::path::PathBuf> {
    let target = user_directory()
        .context("could not find an application data directory; pass --data-dir")?;
    if !has_account_data(&target) {
        let legacy = LEGACY_DIRECTORIES
            .iter()
            .filter_map(|(qualifier, organization, application)| {
                directories::ProjectDirs::from(qualifier, organization, application)
            })
            .map(|dirs| dirs.data_local_dir().to_owned())
            .find(|legacy| has_account_data(legacy));
        if let Some(legacy) = legacy {
            let _ = migrate_legacy_data_dir(&legacy, &target);
        }
    }
    Ok(target)
}

/// Hushroom's own directory for this user, whichever `--data-dir` a start was
/// given. Nothing is made or copied.
pub fn user_directory() -> Option<std::path::PathBuf> {
    directories::ProjectDirs::from("org", "hivetalk", "Hushroom")
        .map(|dirs| dirs.data_local_dir().to_owned())
}

/// The data directories of the apps Hushroom descends from, newest first.
const LEGACY_DIRECTORIES: &[(&str, &str, &str)] = &[
    ("chat.umbra", "umbra", "Umbra"),
    ("io.github", "yapfast", "Yapfast"),
];

/// Whether `directory` holds an account or saved settings.
fn has_account_data(directory: &std::path::Path) -> bool {
    directory.join("staircase").exists() || directory.join("layout.json").exists()
}

fn migrate_legacy_data_dir(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        // Locks, sockets and logs belong to the running app; `*.backup-*`
        // are copies people keep beside their data.
        if matches!(
            name_str.as_ref(),
            "instance.lock" | "instance.socket" | "yapfast.log" | "umbra.log"
        ) || name_str.contains(".backup-")
        {
            continue;
        }
        let src_path = entry.path();
        let dst_path = dst.join(&name);
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            migrate_legacy_data_dir(&src_path, &dst_path)?;
        } else if file_type.is_file() && !dst_path.exists() {
            std::fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

/// Check linked native services without a session, network request or audio device.
pub async fn check_build() {
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    #[cfg(feature = "cordn")]
    hushroom_cordn::smoke_check();
}

#[cfg(test)]
mod tests {
    use super::migrate_legacy_data_dir;

    #[test]
    fn legacy_yapfast_data_migrates_without_lock_files() {
        let root = tempfile::tempdir().unwrap();
        let legacy = root.path().join("legacy");
        let target = root.path().join("target");
        std::fs::create_dir_all(legacy.join("staircase").join("keys")).unwrap();
        std::fs::write(legacy.join("layout.json"), br#"{"ok":true}"#).unwrap();
        std::fs::write(legacy.join("staircase").join("keys").join("id"), b"secret").unwrap();
        std::fs::write(legacy.join("instance.lock"), b"123").unwrap();
        std::fs::write(legacy.join("instance.socket"), b"sock").unwrap();
        std::fs::write(legacy.join("yapfast.log"), b"log").unwrap();

        migrate_legacy_data_dir(&legacy, &target).unwrap();

        assert_eq!(
            std::fs::read(target.join("layout.json")).unwrap(),
            br#"{"ok":true}"#
        );
        assert_eq!(
            std::fs::read(target.join("staircase").join("keys").join("id")).unwrap(),
            b"secret"
        );
        assert!(!target.join("instance.lock").exists());
        assert!(!target.join("instance.socket").exists());
        assert!(!target.join("yapfast.log").exists());
    }

    #[test]
    fn umbra_data_migrates_without_its_log_or_kept_backups() {
        let root = tempfile::tempdir().unwrap();
        let legacy = root.path().join("legacy");
        let target = root.path().join("target");
        std::fs::create_dir_all(legacy.join("staircase")).unwrap();
        std::fs::write(legacy.join("staircase").join("staircase.sqlite3"), b"db").unwrap();
        std::fs::write(legacy.join("umbra.log"), b"log").unwrap();
        std::fs::create_dir_all(legacy.join("data.backup-pre-1234")).unwrap();
        std::fs::write(legacy.join("data.backup-pre-1234").join("layout.json"), b"{}").unwrap();
        std::fs::write(legacy.join("umbra.backup-pre-1234"), b"binary").unwrap();
        assert!(super::has_account_data(&legacy));
        assert!(!super::has_account_data(&target));

        migrate_legacy_data_dir(&legacy, &target).unwrap();

        assert!(super::has_account_data(&target));
        assert_eq!(
            std::fs::read(target.join("staircase").join("staircase.sqlite3")).unwrap(),
            b"db"
        );
        assert!(!target.join("umbra.log").exists());
        assert!(!target.join("data.backup-pre-1234").exists());
        assert!(!target.join("umbra.backup-pre-1234").exists());
    }
}
