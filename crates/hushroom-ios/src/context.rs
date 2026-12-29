//! Data-directory resolution. Application Support is the correct home on
//! iOS for the account database and MLS state: private to the app, backed
//! up across device restores, and invisible to the user-facing Files
//! document picker. Fails closed if the system cannot name one, matching
//! the Android crate — a store opened in a scratch location would look
//! signed-out on every cold start.

#[cfg(target_os = "ios")]
mod imp {
    use std::path::PathBuf;

    use anyhow::{Result, anyhow};

    pub fn ios_data_dir() -> Result<PathBuf> {
        let base = gpui_mobile::packages::path_provider::support_directory()
            .map_err(|err| anyhow!("Application Support directory unavailable: {err}"))?;
        let dir = base.join("hushroom");
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }
}

#[cfg(target_os = "ios")]
pub use imp::*;
