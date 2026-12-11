//! Discord protocol link handling stub and Windows toast registration helpers.

use std::path::Path;

/// Whether this platform can claim Discord's protocol links.
#[allow(dead_code)]
pub const SUPPORTED: bool = false;

/// Whether Discord protocol links open in this Hushroom.
#[allow(dead_code)]
pub fn discord_enabled(_root: &Path) -> bool {
    false
}

/// Claims Discord protocol links for this Hushroom, or gives them back.
pub fn set_discord_enabled(_root: &Path, _enabled: bool) -> std::io::Result<()> {
    Ok(())
}

/// Points a claimed registration at this Hushroom after its folder moved.
#[allow(dead_code)]
pub fn refresh(_root: &Path) {}

// src/notify.rs registers Hushroom's toasts with it on Windows.
#[cfg(windows)]
pub(crate) use windows::set_string;

#[cfg(windows)]
mod windows {
    use std::{io, path::Path};

    use windows_sys::Win32::{
        Foundation::{ERROR_SUCCESS, WIN32_ERROR},
        System::Registry::{HKEY_CURRENT_USER, REG_SZ, REG_VALUE_TYPE, RegSetKeyValueW},
    };

    pub(crate) fn set_string(key: &str, name: Option<&str>, value: &str) -> io::Result<()> {
        set_value(key, name, value, REG_SZ)
    }

    /// Writes a string value of `kind`, REG_SZ or REG_EXPAND_SZ.
    fn set_value(
        key: &str,
        name: Option<&str>,
        value: &str,
        kind: REG_VALUE_TYPE,
    ) -> io::Result<()> {
        let value = wide(value);
        let status = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                wide(key).as_ptr(),
                name.map(wide)
                    .as_ref()
                    .map_or(std::ptr::null(), Vec::as_ptr),
                kind,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            )
        };
        checked(status)
    }

    fn checked(status: WIN32_ERROR) -> io::Result<()> {
        match status {
            ERROR_SUCCESS => Ok(()),
            status => Err(io::Error::from_raw_os_error(status as i32)),
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }
}
