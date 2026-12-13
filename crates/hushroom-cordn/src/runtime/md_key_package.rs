//! The account's last-resort key package across its devices (Cordn
//! multi-device 11.5).
//!
//! An invitation opens only where the private half of the key package it
//! was made with is. The account keeps one last-resort package, served by
//! every coordinator it uses, and the meta document carries it with its
//! private half and the coordinators it is published on, so that each
//! device of the account takes it in and an invitation made with it opens
//! on any of them.

use super::*;
use crate::md::documents::LastResortKeyPackageEntry;
use crate::mls::codecs::{decode_key_package_bundle, inspect_key_package};

impl AccountRuntime {
    /// The key package reference of the meta document's last-resort entry,
    /// as the tip last had it.
    fn meta_last_resort_ref(&self) -> Option<String> {
        let state = self.store.locked().load_md_state().ok()?;
        let entry = state.last_meta?.last_resort_key_package?;
        let kp_bytes = B64.decode(entry.key_package).ok()?;
        inspect_key_package(&kp_bytes).ok().map(|i| i.kp_ref_hex)
    }

    /// The last-resort key package every coordinator should serve for the
    /// account: the meta document's, once this device holds it and it is
    /// published somewhere, else this device's own.
    pub(super) fn account_last_resort(&self) -> Result<Option<KeyPackageRecord>, RuntimeError> {
        let preferred = self.meta_last_resort_ref();
        Ok(self
            .store
            .locked()
            .account_last_resort(preferred.as_deref())?)
    }

    /// Notes that a coordinator serves a last-resort package of this
    /// device's; the other devices hear of it with the next meta document.
    pub(super) fn note_last_resort_claim(
        &self,
        kp_ref: &str,
        pk: &str,
    ) -> Result<(), RuntimeError> {
        let changed = {
            let store = self.store.locked();
            let changed = store.claim_last_resort(kp_ref, pk)?;
            if changed {
                store.note_md_claims_changed()?;
            }
            changed
        };
        if changed {
            self.wake_md_publisher();
        }
        Ok(())
    }

    /// Notes that a coordinator no longer serves a key package.
    /// Only a claim there was is news for the other devices.
    pub(super) fn note_claim_dropped(&self, kp_ref: &str, pk: &str) -> Result<(), RuntimeError> {
        let dropped = {
            let store = self.store.locked();
            let dropped = store.drop_key_package_claim(kp_ref, pk)?;
            if dropped {
                store.note_md_claims_changed()?;
            }
            dropped
        };
        if dropped {
            self.wake_md_publisher();
        }
        Ok(())
    }

    /// The last-resort entry the meta document should carry: the account's
    /// package with the coordinators it is published on. With none
    /// published, what the tip carries stays: a package published nowhere
    /// does not take its place.
    pub(super) fn md_last_resort_entry(
        &self,
        carried: Option<&LastResortKeyPackageEntry>,
    ) -> Result<Option<LastResortKeyPackageEntry>, RuntimeError> {
        let Some(rec) = self.account_last_resort()? else {
            return Ok(carried.cloned());
        };
        let coordinators = self.store.locked().key_package_claims(&rec.kp_ref)?;
        Ok(Some(LastResortKeyPackageEntry {
            key_package: B64.encode(&rec.kp_bytes),
            private_key_package: B64.encode(&rec.priv_bytes),
            coordinators: Some(coordinators),
        }))
    }

    /// Takes in the meta document's last-resort key package, so invitations
    /// made with it open here, and where it is published, unless this
    /// device's own word on that has not gone out yet. Returns whether
    /// anything changed. A package that is not the account's, not a
    /// last-resort one or whose private half does not match is refused.
    pub(super) fn adopt_last_resort(
        &self,
        entry: &LastResortKeyPackageEntry,
    ) -> Result<bool, RuntimeError> {
        let refused =
            |why: &str| RuntimeError::Invalid(format!("the meta document's key package {why}"));
        let kp_bytes = B64
            .decode(&entry.key_package)
            .map_err(|_| refused("is not base64"))?;
        let mut priv_bytes = zeroize::Zeroizing::new(
            B64.decode(&entry.private_key_package)
                .map_err(|_| refused("has a private half that is not base64"))?,
        );
        let info = inspect_key_package(&kp_bytes).map_err(|e| refused(&e.to_string()))?;
        if !info
            .identity_hex
            .eq_ignore_ascii_case(self.signer.pubkey_hex())
        {
            return Err(refused("is another account's"));
        }
        if !info.is_last_resort {
            return Err(refused("is not a last-resort package"));
        }
        let bundle = decode_key_package_bundle(&kp_bytes, &priv_bytes)
            .map_err(|e| refused(&e.to_string()))?;
        // Each private key against the public one the package names: the
        // init key opens invitations, the leaf's keys are this account's
        // place in a group it joins.
        use crate::mls::crypto::{ed25519_public_from_private, x25519_public_from_private};
        let leaf = &bundle.key_package.leaf_node;
        let matches = x25519_public_from_private(&bundle.init_private_key)
            .is_ok_and(|k| k == bundle.key_package.init_key)
            && x25519_public_from_private(&bundle.encryption_private_key)
                .is_ok_and(|k| k == leaf.encryption_key)
            && ed25519_public_from_private(&bundle.signature_private_key)
                .is_ok_and(|k| k == leaf.signature_key);
        if !matches {
            return Err(refused("has a private half that does not match it"));
        }
        let kp_ref = info.kp_ref_hex;
        let store = self.store.locked();
        let mut changed = false;
        if store.load_key_package(&kp_ref)?.is_none() {
            store.save_key_package(&KeyPackageRecord {
                kp_ref: kp_ref.clone(),
                coordinator_pubkey: entry
                    .coordinators
                    .as_ref()
                    .and_then(|c| c.first())
                    .map(|c| c.to_ascii_lowercase())
                    .unwrap_or_default(),
                kp_bytes,
                // Moved, not copied: the record wipes it when dropped.
                priv_bytes: std::mem::take(&mut *priv_bytes),
                is_last_resort: true,
                consumed: false,
                created_at: now_unix_millis(),
            })?;
            changed = true;
        }
        if let Some(coordinators) = &entry.coordinators
            && !store.md_claims_unsent()?
        {
            changed |= store.set_last_resort_claims(&kp_ref, coordinators)?;
        }
        if changed {
            tracing::info!("took in the account's last-resort key package from another device");
        }
        Ok(changed)
    }

    /// What follows taking in a key package: invitations made with it,
    /// already here, are read, and the key package views are asked again.
    pub(super) fn after_last_resort_adopted(&self) {
        if self.read_pending_welcomes().unwrap_or(0) > 0 {
            let _ = self.events_tx.send(RuntimeEvent::WelcomesUpdated);
        }
        let _ = self.events_tx.send(RuntimeEvent::KeyPackagesChanged);
    }
}
