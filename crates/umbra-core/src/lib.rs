//! Umbra's application state and native network services, independent of the UI.
//! Cordn, Matrix, and Discord are the `cordn`, `matrix`, and `discord` Cargo features.
// Matrix sync's encrypted-event futures exceed rustc's default trait depth.
#![recursion_limit = "256"]
// Allow unused internal helpers when networks or voice are compiled selectively.
#![allow(dead_code)]

use anyhow::Context;
/// What a client may use of the Cordn protocol crate directly: parsing and
/// building share links, and the built-in emoji packs. Everything else about
/// an account goes through [`chat`]'s commands and events, so a client never
/// holds the protocol's runtime or store.
#[cfg(feature = "cordn")]
pub mod cordn {
    pub use umbra_cordn::codec::nip30::{BuiltInPack, Nip30};
    pub use umbra_cordn::group_ref::GroupRef;
    pub use umbra_cordn::links;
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
pub mod discord;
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

/// Install the TLS provider before starting Matrix or calling services.
pub fn init_tls() -> anyhow::Result<()> {
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .map_err(|_| anyhow::anyhow!("could not initialize the TLS provider"))
}

/// Where Umbra keeps its sessions and local settings unless given --data-dir.
///
/// On first run after migrating from Yapfast, copies existing data from the
/// legacy `io.github/yapfast/Yapfast` local data directory when present and
/// Umbra's directory does not yet contain `staircase` or `layout.json`.
pub fn default_directory() -> anyhow::Result<std::path::PathBuf> {
    let target = directories::ProjectDirs::from("chat.umbra", "umbra", "Umbra")
        .map(|dirs| dirs.data_local_dir().to_owned())
        .context("could not find an application data directory; pass --data-dir")?;
    if !target.join("staircase").exists() && !target.join("layout.json").exists() {
        if let Some(legacy_dirs) = directories::ProjectDirs::from("io.github", "yapfast", "Yapfast")
        {
            let legacy = legacy_dirs.data_local_dir();
            if legacy.exists() {
                let _ = migrate_legacy_data_dir(legacy, &target);
            }
        }
    }
    Ok(target)
}

fn migrate_legacy_data_dir(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if matches!(
            name_str.as_ref(),
            "instance.lock" | "instance.socket" | "yapfast.log"
        ) {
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
    umbra_cordn::smoke_check();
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
}
