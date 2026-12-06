//! Wiping MLS secrets from memory when the value that holds them drops.
//!
//! The group's secrets are plain byte vectors in public fields, as the code
//! that reads and writes them expects. [`wipe_on_drop!`] names which fields
//! of a type are secret and overwrites them with zeros when a value of the
//! type drops, so a past epoch's keys, a used path secret or a group that was
//! left do not stay readable in freed memory. A copy made with `clone` is
//! wiped when it drops in turn.
//!
//! A secret that is replaced, removed or cleared while its holder lives is
//! wiped by [`replace`], [`insert`], [`retain`] and [`clear`], which stand in
//! for the plain assignment and map calls.
//!
//! What this does not reach: bytes a vector left behind when it grew, values
//! a function returns before the caller stores them, and copies inside the
//! cipher implementations.

use std::collections::BTreeMap;

use zeroize::Zeroize;

pub(crate) trait Wipe {
    fn wipe(&mut self);
}

impl Wipe for Vec<u8> {
    fn wipe(&mut self) {
        self.zeroize();
    }
}

impl Wipe for Option<Vec<u8>> {
    fn wipe(&mut self) {
        if let Some(bytes) = self {
            bytes.zeroize();
        }
    }
}

impl<K, V: Wipe> Wipe for BTreeMap<K, V> {
    fn wipe(&mut self) {
        for secret in self.values_mut() {
            secret.wipe();
        }
    }
}

/// Puts `new` in a secret's place, wiping what was there. A plain assignment
/// frees the old bytes as they are.
pub(crate) fn replace<V: Wipe>(slot: &mut V, new: V) {
    slot.wipe();
    *slot = new;
}

/// `map.insert`, wiping a secret the key already had.
pub(crate) fn insert<K: Ord, V: Wipe>(map: &mut BTreeMap<K, V>, key: K, secret: V) {
    if let Some(mut old) = map.insert(key, secret) {
        old.wipe();
    }
}

/// `map.retain`, wiping the secrets it lets go of.
pub(crate) fn retain<K: Ord, V: Wipe>(map: &mut BTreeMap<K, V>, mut keep: impl FnMut(&K) -> bool) {
    map.retain(|key, secret| {
        let kept = keep(key);
        if !kept {
            secret.wipe();
        }
        kept
    });
}

/// `map.clear`, wiping every secret first.
pub(crate) fn clear<K, V: Wipe>(map: &mut BTreeMap<K, V>) {
    map.wipe();
    map.clear();
}

/// `wipe_on_drop!(Type { field, field })`: the named fields are wiped when a
/// `Type` drops.
macro_rules! wipe_on_drop {
    ($type:ty { $($field:ident),+ $(,)? }) => {
        impl $crate::mls::wipe::Wipe for $type {
            fn wipe(&mut self) {
                $( $crate::mls::wipe::Wipe::wipe(&mut self.$field); )+
            }
        }

        impl Drop for $type {
            fn drop(&mut self) {
                $crate::mls::wipe::Wipe::wipe(self);
            }
        }
    };
}
pub(crate) use wipe_on_drop;

#[cfg(test)]
mod tests {
    use super::*;

    struct Held {
        secret: Vec<u8>,
        maybe: Option<Vec<u8>>,
        by_node: BTreeMap<usize, Vec<u8>>,
        public: Vec<u8>,
    }
    wipe_on_drop!(Held {
        secret,
        maybe,
        by_node
    });

    #[test]
    fn the_named_fields_are_wiped_and_the_others_are_left() {
        let mut held = Held {
            secret: vec![7; 32],
            maybe: Some(vec![8; 16]),
            by_node: BTreeMap::from([(3, vec![9; 8])]),
            public: vec![1; 4],
        };
        let secret = (held.secret.as_ptr(), held.secret.len());
        let maybe = held.maybe.as_ref().map(|v| (v.as_ptr(), v.len())).unwrap();
        let by_node = held.by_node.get(&3).map(|v| (v.as_ptr(), v.len())).unwrap();
        // What the drop runs, on a value that still owns its memory.
        held.wipe();
        for (start, len) in [secret, maybe, by_node] {
            // SAFETY: wiping empties a vector and keeps its allocation, and
            // `held` is alive until the end of the test.
            let bytes = unsafe { std::slice::from_raw_parts(start, len) };
            assert!(bytes.iter().all(|&byte| byte == 0));
        }
        assert!(held.secret.is_empty());
        assert_eq!(held.maybe.as_deref(), Some(&[][..]));
        assert_eq!(held.public, [1; 4]);
    }

    /// Counts how often it is wiped, where a test cannot look at memory
    /// that has been freed.
    #[derive(Clone, Default)]
    struct Probe(std::rc::Rc<std::cell::Cell<u32>>);

    impl Probe {
        fn wipes(&self) -> u32 {
            self.0.get()
        }
    }

    impl Wipe for Probe {
        fn wipe(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }

    struct Watched {
        probe: Probe,
    }
    wipe_on_drop!(Watched { probe });

    #[test]
    fn dropping_a_value_wipes_it() {
        let probe = Probe::default();
        let watched = Watched {
            probe: probe.clone(),
        };
        assert_eq!(probe.wipes(), 0);
        drop(watched);
        assert_eq!(probe.wipes(), 1);
    }

    #[test]
    fn a_secret_that_is_replaced_or_let_go_is_wiped_first() {
        let (old, new) = (Probe::default(), Probe::default());
        let mut slot = old.clone();
        replace(&mut slot, new.clone());
        assert_eq!((old.wipes(), new.wipes()), (1, 0));

        let probes: Vec<Probe> = (0..4).map(|_| Probe::default()).collect();
        let mut map: BTreeMap<usize, Probe> = probes.iter().cloned().enumerate().collect();
        let wipes = |probes: &[Probe]| probes.iter().map(Probe::wipes).collect::<Vec<_>>();

        // A key that had a secret: the old one is wiped, the new one is not.
        let newer = Probe::default();
        insert(&mut map, 0, newer.clone());
        assert_eq!(wipes(&probes), [1, 0, 0, 0]);
        assert_eq!(newer.wipes(), 0);
        // A key that had none.
        insert(&mut map, 9, Probe::default());
        assert_eq!(wipes(&probes), [1, 0, 0, 0]);

        retain(&mut map, |&key| key != 1 && key != 9);
        assert_eq!(wipes(&probes), [1, 1, 0, 0]);
        assert_eq!(map.keys().copied().collect::<Vec<_>>(), [0, 2, 3]);

        clear(&mut map);
        assert_eq!(wipes(&probes), [1, 1, 1, 1]);
        assert_eq!(newer.wipes(), 1);
        assert!(map.is_empty());
    }

    #[test]
    fn a_groups_wipe_reaches_its_keys_and_its_epoch_secrets() {
        use crate::mls::CordnGroup;
        let identity = "11".repeat(32);
        let mut group = CordnGroup::create("wipe-test", &identity, None).unwrap();
        let inner = &mut group.inner;
        assert!(!inner.signing_private_key.is_empty());
        assert!(!inner.encryption_private_key.is_empty());
        assert!(!inner.init_secret.is_empty());
        assert!(!inner.epoch_secrets.exporter_secret.is_empty());
        assert!(!inner.epoch_secrets.encryption_secret.is_empty());
        // What the drops of the group and of its epoch secrets run.
        inner.wipe();
        inner.epoch_secrets.wipe();
        assert!(inner.signing_private_key.is_empty());
        assert!(inner.encryption_private_key.is_empty());
        assert!(inner.init_secret.is_empty());
        assert!(inner.epoch_secrets.exporter_secret.is_empty());
        assert!(inner.epoch_secrets.encryption_secret.is_empty());
    }
}
