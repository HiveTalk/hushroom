//! Umbra's application state and native network services, independent of the UI.
//! Staircase, Matrix, and Discord are the `staircase`, `matrix`, and `discord` Cargo features.
// Matrix sync's encrypted-event futures exceed rustc's default trait depth.
#![recursion_limit = "256"]
// Allow unused internal helpers when networks or voice are compiled selectively.
#![cfg_attr(
    not(all(feature = "matrix", feature = "discord")),
    allow(dead_code)
)]

use anyhow::Context;
/// The Discord protocol, for clients that hand the application Discord's
/// state themselves, as the UI's tests do.
#[cfg(feature = "discord")]
pub use umbra_discord;
/// What a client may use of the Cordn protocol crate directly: parsing and
/// building share links, and the built-in emoji packs. Everything else about
/// an account goes through [`chat`]'s commands and events, so a client never
/// holds the protocol's runtime or store.
#[cfg(feature = "staircase")]
pub mod cordn {
    pub use umbra_staircase::codec::nip30::{BuiltInPack, Nip30};
    pub use umbra_staircase::group_ref::GroupRef;
    pub use umbra_staircase::links;
}

pub mod application;
mod audio_io;
pub use audio_io::set_windows_effects;
pub mod backend;
pub mod blocks;
#[cfg(feature = "matrix")]
pub mod calls;
pub mod camera;
pub mod chat;
pub mod cli;
#[cfg(feature = "discord")]
pub mod clip;
pub mod clock;
#[cfg(feature = "discord")]
mod declick;
#[cfg(feature = "discord")]
pub mod decode;
#[cfg(feature = "discord")]
mod dereverb;
pub mod discord;
#[cfg(feature = "discord")]
pub mod discord_audio;
#[cfg(feature = "discord")]
pub mod discord_link;
#[cfg(feature = "discord")]
pub mod discord_text;
#[cfg(feature = "discord")]
mod discord_video;
#[cfg(feature = "discord")]
mod discord_voice;
#[cfg(feature = "discord")]
pub mod encode;
#[cfg(feature = "matrix")]
pub mod experiment;
pub mod frames;
#[cfg(feature = "staircase")]
pub mod git_links;
pub mod leveling;
pub mod links;
pub mod logging;
#[cfg(feature = "discord")]
mod lottie;
#[cfg(feature = "matrix")]
mod matrix_chat;
#[cfg(feature = "matrix")]
mod matrix_media;
#[cfg(feature = "matrix")]
mod matrix_video;
#[cfg(feature = "matrix")]
mod matrix_voice;
pub mod mention;
pub mod meter;
pub mod network;
pub mod noise;
pub mod picture;
#[cfg(feature = "discord")]
pub mod playback;
pub mod push_to_talk;
#[cfg(feature = "discord")]
pub mod ring;
pub mod runtime;
#[cfg(feature = "matrix")]
pub mod session;
#[cfg(feature = "discord")]
pub mod soundboard;
pub mod sounds;
pub mod spoiler;
#[cfg(feature = "staircase")]
pub mod staircase_chat;
#[cfg(feature = "staircase")]
mod staircase_voice;
#[cfg(feature = "discord")]
pub mod stream_audio;
#[cfg(feature = "discord")]
pub mod stream_worker;
pub mod video;
pub mod video_player;
pub mod voice;
#[cfg(feature = "matrix")]
pub mod voice_demo;
#[cfg(feature = "discord")]
mod voice_message;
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

/// Keeps the cookies Discord sets, and the account as last seen, in `root`
/// across restarts.
#[cfg(feature = "discord")]
pub fn keep_discord_files(root: &std::path::Path) {
    umbra_discord::cookies::keep_in(root.join("discord-cookies.json"));
    umbra_discord::cache::keep_in(root.join("discord-account.json"));
}

/// Check linked native services without a session, network request or audio device.
pub async fn check_build() {
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    #[cfg(feature = "staircase")]
    umbra_staircase::smoke_check();
    #[cfg(feature = "matrix")]
    {
        calls::check_native_build();
        let _ = matrix_sdk::Client::builder();
    }
    #[cfg(feature = "discord")]
    {
        let _ = umbra_discord::voice::live_microphone();
        check_opus();
    }
}

/// Encodes a tone with Opus and decodes it again. Discord calls' Opus is the
/// libopus inside libwebrtc's archive, called directly, so this checks it
/// links and works on each platform.
#[cfg(feature = "discord")]
fn check_opus() {
    const RATE: u32 = 48_000;
    const FRAME: usize = RATE as usize / 50;
    let tone: Vec<f32> = (0..FRAME)
        .flat_map(|at| {
            let sample = 0.5 * (at as f32 * 440.0 * std::f32::consts::TAU / RATE as f32).sin();
            [sample, sample]
        })
        .collect();
    let mut encoder =
        umbra_discord::opus::Encoder::new(2, umbra_discord::opus::Application::Audio, 128_000)
            .expect("an Opus encoder");
    let mut decoder = umbra_discord::opus::Decoder::new(2).expect("an Opus decoder");
    let mut packet = [0u8; 4000];
    let mut decoded = vec![0i16; FRAME * 2];
    // The first frames are mostly the encoder's lookahead.
    for _ in 0..5 {
        let size = encoder
            .encode_float(&tone, &mut packet)
            .expect("Opus encodes");
        let frames = decoder
            .decode(&packet[..size], &mut decoded, false)
            .expect("Opus decodes");
        assert_eq!(frames, FRAME, "Opus decoded the wrong length");
    }
    let peak = decoded.iter().fold(0f32, |peak, &sample| {
        peak.max(f32::from(sample).abs() / 32_768.0)
    });
    assert!(peak > 0.3, "Opus lost the tone: its peak is {peak}");
}

/// Cargo runs library tests from the crate directory; retain workspace-local fixtures.
#[cfg(all(test, feature = "matrix"))]
fn test_data_directory() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(".local")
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
