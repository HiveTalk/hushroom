//! A new pairing code for the account's devices (Cordn multi-device 11),
//! and what a device notices when another has stopped syncing with it.
//!
//! The pairing code holds where the tip is and the throwaway key that
//! writes it, nothing that opens the documents: the tip is sealed to the
//! account's own key. Someone who has a code that leaked can hold the
//! devices' sync back, by putting an older tip back, and see when they
//! sync, no more. A new code moves the tip to a new address under a new
//! key; each other device then has to be given the new code.

use super::md_documents::{MD_LOCK, Sealer};
use super::*;
use crate::md::MetaDocument;
use crate::md::documents::Document;

impl AccountRuntime {
    /// Moves the tip to a new address under a new throwaway key and returns
    /// the pairing code for it (11). What this device has goes out first;
    /// the new tip lists the same documents, with the meta document sent
    /// again under the new key, so that no device still on the old code
    /// deletes it from under the new tip (12). The other devices stop
    /// syncing with this one until they are paired with the new code.
    pub async fn rotate_pairing_code(&self) -> Result<String, RuntimeError> {
        let cfg = self.md_config()?;
        if !self.md_ready(&cfg) {
            return Err(RuntimeError::Invalid(
                "sync is off, so there is no pairing code to replace".into(),
            ));
        }
        let first = self.publish_multi_device().await?;
        if let Some(why) = first.deferred {
            return Err(RuntimeError::Invalid(format!(
                "this device's changes could not go out first, so the pairing code is unchanged ({why})"
            )));
        }

        let lock = self.group_lock(MD_LOCK).await;
        let _guard = lock.lock().await;
        let cfg = self.md_config()?;
        if !self.md_ready(&cfg) {
            return Err(RuntimeError::Invalid(
                "sync is off, so there is no pairing code to replace".into(),
            ));
        }
        let tip = self.read_tip(&cfg).await?;
        if tip.answered == 0 {
            return Err(RuntimeError::Invalid(
                "no relay answered, so the pairing code is unchanged".into(),
            ));
        }
        let contents = match (&tip.outer, tip.contents) {
            (Some(_), Some(contents)) => contents,
            (Some(_), None) => {
                return Err(RuntimeError::Invalid(
                    "the tip does not open with this account, so the pairing code is unchanged"
                        .into(),
                ));
            }
            (None, _) => {
                return Err(RuntimeError::Invalid(
                    "the relays hold no tip yet, so the pairing code is unchanged".into(),
                ));
            }
        };
        let taken = self.take_in(&cfg, &contents).await?;
        if !taken.unresolved.is_empty() {
            return Err(RuntimeError::Invalid(
                "a document the tip lists could not be read, so the pairing code is unchanged"
                    .into(),
            ));
        }

        let eph = NostrKeys::generate();
        let d_tag = crate::chat::folders::random_id();
        // Sealed as the tip says: a tip with no document key (the reference
        // client's) stays without one, or its devices could not read it.
        let sealer = match contents.dek_private_key_hex.as_deref() {
            Some(dek) => Sealer::Dek(
                DekSeal::from_secret_hex(dek).map_err(|e| RuntimeError::Invalid(e.to_string()))?,
            ),
            None => Sealer::Owner,
        };
        let mut next = contents.clone();
        let mut new_meta = None;
        if let Some(address) = &contents.meta {
            let servers = self.document_servers(&cfg, &contents);
            let opener = match &sealer {
                Sealer::Dek(dek) => super::md_documents::Opener::Dek(dek.clone()),
                Sealer::Owner => super::md_documents::Opener::Owner,
            };
            let Document::Meta(meta) = self.fetch_document(&servers, address, &opener).await?
            else {
                return Err(RuntimeError::Invalid(
                    "the tip's meta document is not one, so the pairing code is unchanged".into(),
                ));
            };
            let meta = MetaDocument {
                issued_at: now_unix_millis(),
                ..meta
            };
            let mut servers = servers;
            let sent = self
                .upload_document(
                    &Document::Meta(meta.clone()),
                    0,
                    &sealer,
                    &eph,
                    &mut servers,
                )
                .await?;
            next.meta = Some(sent.clone());
            new_meta = Some((sent, meta));
        }

        let relays = self.effective_tip_relays(&cfg.relays);
        let created_at = tip
            .outer
            .as_ref()
            .map_or(now_unix_secs(), |e| now_unix_secs().max(e.created_at + 1));
        let event = Tip::build_with_signer(&self.signer, &eph, &d_tag, &next, created_at)
            .await
            .map_err(|e| RuntimeError::Invalid(e.to_string()))?;
        // Sent with a tip from here on, even if no relay says so (12).
        if let Some((address, _)) = &new_meta {
            self.note_documents_sent(std::slice::from_ref(address))?;
        }
        self.relays
            .publish(&relays, event, super::md_documents::WAIT)
            .await
            .map_err(|e| {
                RuntimeError::Invalid(format!(
                    "no relay took the new tip, so the pairing code is unchanged ({e})"
                ))
            })?;

        let naddr = Naddr {
            kind: u32::from(TIP_OUTER_KIND),
            pubkey_hex: eph.public_key_hex().to_string(),
            identifier: d_tag.clone(),
            relays: relays.clone(),
        };
        let code = encode_connection_string(&naddr, &eph.secret_hex())
            .ok_or_else(|| RuntimeError::Invalid("Failed to encode connection string".into()))?;
        {
            let store = self.store.locked();
            let mut cfg = store.load_md_config()?;
            let old = std::mem::replace(&mut cfg.eph_hex, eph.secret_hex());
            if !old.is_empty() && !cfg.retired_eph.contains(&old) {
                cfg.retired_eph.push(old);
            }
            cfg.d_tag = d_tag;
            cfg.relays = relays;
            cfg.connection_string = Some(code.clone());
            cfg.last_synced_at = Some(now_unix_secs());
            store.save_md_config(&cfg)?;
            if let Some((address, meta)) = new_meta {
                let mut state = store.load_md_state()?;
                state.meta = Some(address);
                state.last_meta = Some(meta);
                store.save_md_state(&state)?;
            }
            store.set_md_sync_stopped(None)?;
        }
        let _ = self.events_tx.send(RuntimeEvent::SettingsChanged);
        Ok(code)
    }

    /// When this device found that another device of the account moved a
    /// group on and that device's state never reached it: sync between them
    /// has stopped, as when a new pairing code was made on one of them and
    /// not given to the other, or the account is used somewhere without
    /// sync. `None` once paired again, given a new code, or dismissed.
    pub fn md_sync_stopped(&self) -> Result<Option<i64>, RuntimeError> {
        Ok(self.store.locked().md_sync_stopped()?)
    }

    /// When sync was found stopped, if it was and that has not been shown
    /// over the chat yet: it is shown there once a stop, and stays in
    /// Settings until it goes.
    pub fn md_sync_stopped_unshown(&self) -> Result<Option<i64>, RuntimeError> {
        let store = self.store.locked();
        Ok(match store.md_sync_stopped()? {
            Some(at) if !store.md_sync_stopped_shown()? => Some(at),
            _ => None,
        })
    }

    /// Notes that the stop was shown over the chat, if there is one.
    pub fn note_md_sync_stopped_shown(&self) -> Result<(), RuntimeError> {
        {
            let store = self.store.locked();
            if store.md_sync_stopped()?.is_none() {
                return Ok(());
            }
            store.set_md_sync_stopped_shown()?;
        }
        let _ = self.events_tx.send(RuntimeEvent::SettingsChanged);
        Ok(())
    }

    /// Forgets that sync was found stopped.
    pub fn dismiss_md_sync_stopped(&self) -> Result<(), RuntimeError> {
        self.store.locked().set_md_sync_stopped(None)?;
        let _ = self.events_tx.send(RuntimeEvent::SettingsChanged);
        Ok(())
    }

    /// Forgets that sync was found stopped, if it was, and says so.
    pub(super) fn clear_md_sync_stopped(&self) -> Result<(), RuntimeError> {
        {
            let store = self.store.locked();
            if store.md_sync_stopped()?.is_none() {
                return Ok(());
            }
            store.set_md_sync_stopped(None)?;
        }
        let _ = self.events_tx.send(RuntimeEvent::SettingsChanged);
        Ok(())
    }

    pub(super) fn note_md_sync_stopped(&self, at_ms: i64) -> Result<(), RuntimeError> {
        {
            let store = self.store.locked();
            if store.md_sync_stopped()?.is_some() {
                return Ok(());
            }
            store.set_md_sync_stopped(Some(at_ms))?;
        }
        tracing::info!("another device's group state never came: sync with it has stopped");
        let _ = self.events_tx.send(RuntimeEvent::SettingsChanged);
        Ok(())
    }

    /// Moves the group's hold back in time by `by_ms`, as if it had waited
    /// that long, for tests.
    #[doc(hidden)]
    pub fn age_md_hold(&self, gid: &str, by_ms: i64) -> Result<(), RuntimeError> {
        let store = self.store.locked();
        if let Some(mut hold) = store.load_md_hold(gid)? {
            hold.since_ms -= by_ms;
            hold.sibling_since_ms -= by_ms;
            store.save_md_hold(gid, Some(&hold))?;
        }
        Ok(())
    }
}
