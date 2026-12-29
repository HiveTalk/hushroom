//! iOS Keychain bridge for the device key that seals the account's
//! `master.key`, the counterpart of Android's `HushroomKeystore` AES-GCM
//! helper. One generic-password item, application-scoped: iOS keys on
//! the keychain `service`/`account` pair and sandboxes items per app, so
//! no access-group or sharing setup is needed. `write_secret` is
//! write-if-absent, matching the Android contract: the first device key
//! wins and later writes are refused so a half-migrated store can never
//! overwrite the sealing key.

#[cfg(target_os = "ios")]
mod imp {
    use anyhow::{Result, anyhow};
    use security_framework::passwords::{
        delete_generic_password, get_generic_password, set_generic_password,
    };

    const SERVICE: &str = "org.hivetalk.hushroom";
    const ACCOUNT: &str = "device-key";

    pub fn read_secret() -> Result<Option<Vec<u8>>> {
        match get_generic_password(SERVICE, ACCOUNT) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(err) if err.code() == -25300 => Ok(None), // errSecItemNotFound
            Err(err) => Err(anyhow!("iOS Keychain read failed: {err}")),
        }
    }

    pub fn write_secret(secret: &[u8]) -> Result<()> {
        if read_secret()?.is_some() {
            // write-if-absent: the sealing key must never be replaced
            // underneath a store it already protects.
            return Ok(());
        }
        set_generic_password(SERVICE, ACCOUNT, secret)
            .map_err(|err| anyhow!("iOS Keychain write failed: {err}"))
    }

    #[allow(dead_code)]
    pub fn delete_secret() -> Result<()> {
        match delete_generic_password(SERVICE, ACCOUNT) {
            Ok(()) => Ok(()),
            Err(err) if err.code() == -25300 => Ok(()),
            Err(err) => Err(anyhow!("iOS Keychain delete failed: {err}")),
        }
    }
}

#[cfg(target_os = "ios")]
pub use imp::*;
