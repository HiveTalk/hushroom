//! The account's key packages, seen from both sides: the ones this device
//! holds and the ones each coordinator lists for the account.
//!
//! A key package is what another member needs to invite this account. A
//! coordinator hands a one-use package out once; the last-resort package it
//! hands out every time, to whoever asks when no other is left, and it
//! keeps one of those per account. An invitation opens only on the device
//! that holds the private half of the package it was made with.

use super::*;

/// Whether invitations for this account on a coordinator open on this
/// device.
#[derive(Clone, Debug)]
pub enum Reachable {
    /// The coordinator serves a last-resort key package this device holds.
    Here(KeyPackageRecord),
    /// The coordinator serves a last-resort key package this device does
    /// not hold, published by another device or by an installation before
    /// this one. Nothing was published in its place.
    Elsewhere(KeyPackageMeta),
}

impl Reachable {
    pub fn is_here(&self) -> bool {
        matches!(self, Self::Here(_))
    }
}

/// One of the account's key packages for a coordinator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyPackageView {
    pub kp_ref: String,
    pub last_resort: bool,
    /// This device holds its private half.
    pub here: bool,
    /// The coordinator lists it, so it can be taken for an invitation.
    /// Never set when the coordinator could not be asked.
    pub published: bool,
    /// An accepted invitation has used it up.
    pub used: bool,
    /// When it was made here, or else when the coordinator took it, in
    /// milliseconds.
    pub at: i64,
}

/// The account's key packages for one coordinator.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CoordinatorKeyPackages {
    pub coordinator: String,
    /// The package invitations are made with first, then newest first.
    pub packages: Vec<KeyPackageView>,
    /// Why the coordinator could not be asked. `packages` then holds what
    /// this device has and says nothing of what is published.
    pub error: Option<String>,
    /// The coordinator serves a last-resort package this device does not
    /// hold, and none that it does.
    pub elsewhere: bool,
    /// The person has said to leave that very package where it is, so they
    /// need not be asked about it again.
    pub elsewhere_left: bool,
}

impl AccountRuntime {
    /// The account's key packages for a coordinator: what this device
    /// holds, set beside what the coordinator lists.
    pub async fn key_packages(
        &self,
        coordinator_pubkey: &str,
    ) -> Result<CoordinatorKeyPackages, RuntimeError> {
        let pk = coordinator_pubkey.to_ascii_lowercase();
        let local: Vec<KeyPackageInfo> = {
            let store = self.store.locked();
            let mut local = Vec::new();
            for k in store.key_package_infos()? {
                // One last-resort package serves several coordinators.
                if k.coordinator_pubkey == pk
                    || (k.is_last_resort && store.key_package_claims(&k.kp_ref)?.contains(&pk))
                {
                    local.push(k);
                }
            }
            local
        };
        let served = match self.session(&pk).await {
            Ok(api) => self.own_key_packages_on(&api, &pk).await,
            Err(e) => Err(e),
        };
        let (served, error) = match served {
            Ok(list) => (list, None),
            Err(e) => (Vec::new(), Some(e.to_string())),
        };
        let mut packages: Vec<KeyPackageView> = local
            .iter()
            .map(|k| KeyPackageView {
                kp_ref: k.kp_ref.clone(),
                last_resort: k.is_last_resort,
                here: true,
                published: served.iter().any(|s| s.kp_ref == k.kp_ref),
                used: k.consumed,
                at: k.created_at,
            })
            .collect();
        packages.extend(
            served
                .iter()
                .filter(|s| !local.iter().any(|k| k.kp_ref == s.kp_ref))
                .map(|s| KeyPackageView {
                    kp_ref: s.kp_ref.clone(),
                    last_resort: s.last_resort,
                    here: false,
                    published: true,
                    used: false,
                    at: s.at,
                }),
        );
        // The served last-resort package leads, then what is published,
        // then the rest; newest first within each.
        packages.sort_by_key(|k| {
            (
                !(k.published && k.last_resort),
                !k.published,
                k.used,
                std::cmp::Reverse(k.at),
            )
        });
        let served_last_resort = |here: bool| {
            packages
                .iter()
                .any(|k| k.published && k.last_resort && k.here == here)
        };
        let elsewhere = served_last_resort(false) && !served_last_resort(true);
        let elsewhere_left = elsewhere && {
            let left = self.store.locked().key_package_left_elsewhere(&pk)?;
            packages
                .iter()
                .find(|k| k.published && k.last_resort)
                .is_some_and(|k| left.as_deref() == Some(k.kp_ref.as_str()))
        };
        Ok(CoordinatorKeyPackages {
            coordinator: pk,
            packages,
            error,
            elsewhere,
            elsewhere_left,
        })
    }

    /// [`Self::key_packages`] for every coordinator of the account, asked
    /// together, in the order the coordinators are kept.
    pub async fn key_packages_everywhere(&self) -> Vec<CoordinatorKeyPackages> {
        let coords = self.store_coordinators().unwrap_or_default();
        futures_util::future::join_all(coords.into_iter().map(|c| async move {
            match self.key_packages(&c.pubkey).await {
                Ok(view) => view,
                Err(e) => CoordinatorKeyPackages {
                    coordinator: c.pubkey,
                    packages: Vec::new(),
                    error: Some(e.to_string()),
                    elsewhere: false,
                    elsewhere_left: false,
                },
            }
        }))
        .await
    }

    /// Notes that the person chose to leave a last-resort package with the
    /// device that published it. They are asked again only about another.
    pub fn leave_key_package_elsewhere(
        &self,
        coordinator_pubkey: &str,
        kp_ref: &str,
    ) -> Result<(), RuntimeError> {
        let store = self.store.locked();
        Ok(store.set_key_package_left_elsewhere(coordinator_pubkey, kp_ref)?)
    }

    /// Makes this device the one invitations on a coordinator open on,
    /// whatever last-resort package the coordinator served before. Pending
    /// invitations made with that one stay with the device that holds it.
    pub async fn take_over_last_resort(
        &self,
        coordinator_pubkey: &str,
    ) -> Result<KeyPackageRecord, RuntimeError> {
        let pk = coordinator_pubkey.to_ascii_lowercase();
        let lock = self.key_package_lock(&pk).await;
        let _held = lock.lock().await;
        let api = self.session(&pk).await?;
        // Bound first: a lock taken in a `match` head is held to its end.
        let this_coordinators = self.store.locked().last_resort_key_package(&pk)?;
        let local = match this_coordinators {
            Some(rec) => Some(rec),
            None => self.account_last_resort()?,
        };
        self.publish_last_resort(&api, &pk, local).await
    }

    /// Publishes a new last-resort key package to a coordinator in place of
    /// the one it serves. The one it replaces stays on this device, so an
    /// invitation already made with it still opens here.
    pub async fn replace_last_resort(
        &self,
        coordinator_pubkey: &str,
    ) -> Result<KeyPackageRecord, RuntimeError> {
        let pk = coordinator_pubkey.to_ascii_lowercase();
        let lock = self.key_package_lock(&pk).await;
        let _held = lock.lock().await;
        let fresh = self.publish_key_package(&pk, true).await?;
        // The reference coordinator keeps one last-resort package for an
        // account and has dropped the old one already. One that keeps both
        // is asked to drop it; a failure here leaves a package served that
        // this device can still open, which costs nothing.
        if let Ok(api) = self.session(&pk).await
            && let Ok(served) = api.kp_list_own(self.signer.pubkey_hex()).await
        {
            let stale: Vec<String> = served
                .into_iter()
                .filter(|k| k.last_resort && k.kp_ref != fresh.kp_ref)
                .map(|k| k.kp_ref)
                .collect();
            if !stale.is_empty() {
                let _ = api.kp_remove(stale).await;
            }
        }
        Ok(fresh)
    }

    /// Takes one key package back from a coordinator and forgets it here.
    /// It need not be in both places, or on this device at all: a package
    /// another device published is the account's to remove too.
    pub async fn remove_key_package(
        &self,
        coordinator_pubkey: &str,
        kp_ref: &str,
    ) -> Result<(), RuntimeError> {
        let pk = coordinator_pubkey.to_ascii_lowercase();
        let api = self.session(&pk).await?;
        // A coordinator refuses to remove what it does not list, so it is
        // asked first.
        let served = self.own_key_packages_on(&api, &pk).await?;
        if served.iter().any(|k| k.kp_ref == kp_ref) {
            api.kp_remove(vec![kp_ref.to_string()])
                .await
                .map_err(|e| RuntimeError::Coordinator(e.to_string()))?;
        }
        // A last-resort package other coordinators serve stays for them.
        self.note_claim_dropped(kp_ref, &pk)?;
        let store = self.store.locked();
        if store.key_package_claims(kp_ref)?.is_empty() {
            store.delete_key_package(kp_ref)?;
        }
        Ok(())
    }

    /// Forgets the one-use key packages for a coordinator that have been
    /// used up. Returns how many there were.
    pub fn clear_used_key_packages(&self, coordinator_pubkey: &str) -> Result<usize, RuntimeError> {
        let store = self.store.locked();
        Ok(store.delete_used_key_packages(coordinator_pubkey)?)
    }

    /// Takes this device's key packages back from every coordinator, as
    /// signing out does: nobody should be invited through a device that is
    /// no longer reading. A package another device published is not
    /// touched, and with sync on neither is the last-resort package: it is
    /// the account's, and the linked devices open invitations made with it
    /// (Cordn multi-device 11.5). The packages stay on this device, and
    /// signing in again publishes its last-resort package once more.
    ///
    /// Returns how many packages were taken back. A coordinator that
    /// cannot be reached keeps its packages; the caller bounds the wait.
    pub async fn withdraw_key_packages(&self) -> usize {
        let shared = self.md_config().map(|c| c.enabled).unwrap_or(false);
        let held: HashSet<String> = {
            let store = self.store.locked();
            store.key_package_infos().unwrap_or_default()
        }
        .into_iter()
        .filter(|k| !(shared && k.is_last_resort))
        .map(|k| k.kp_ref)
        .collect();
        let coords = self.store_coordinators().unwrap_or_default();
        let held = &held;
        futures_util::future::join_all(coords.into_iter().map(|c| async move {
            let api = self.session(&c.pubkey).await.ok()?;
            let served = api.kp_list_own(self.signer.pubkey_hex()).await.ok()?;
            let ours: Vec<String> = served
                .into_iter()
                .map(|k| k.kp_ref)
                .filter(|kp_ref| held.contains(kp_ref))
                .collect();
            if ours.is_empty() {
                return Some(0);
            }
            let removed = api.kp_remove(ours).await.ok()?;
            Some(removed.kp_refs.len())
        }))
        .await
        .into_iter()
        .flatten()
        .sum()
    }
}
