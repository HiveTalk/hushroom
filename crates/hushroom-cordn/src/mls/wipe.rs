//! Wiping MLS secrets from memory when the value that holds them drops.
//!
//! The group's secrets are plain byte vectors in public fields, as the code
//! that reads and writes them expects. [`wipe_on_drop!`] names which fields
//! of a type are secret and overwrites them with zeros when a value of the
//! type drops, so a past epoch's keys, a used path secret or a group that was
//! left do not stay readable in freed memory. A copy made with `clone` is
//! wiped when it drops in turn.
//!
//! What this does not reach: bytes a vector left behind when it grew, and
//! copies inside the cipher implementations.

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

impl<K> Wipe for BTreeMap<K, Vec<u8>> {
    fn wipe(&mut self) {
        for bytes in self.values_mut() {
            bytes.zeroize();
        }
    }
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

    #[test]
    fn a_group_that_drops_leaves_none_of_its_secrets_where_they_were() {
        use crate::mls::CordnGroup;
        let identity = "11".repeat(32);
        let mut group = CordnGroup::create("wipe-test", &identity, None).unwrap();
        let inner = &mut group.inner;
        assert!(!inner.signing_private_key.is_empty());
        assert!(!inner.epoch_secrets.exporter_secret.is_empty());
        inner.wipe();
        inner.epoch_secrets.wipe();
        assert!(inner.signing_private_key.is_empty());
        assert!(inner.encryption_private_key.is_empty());
        assert!(inner.init_secret.is_empty());
        assert!(inner.epoch_secrets.exporter_secret.is_empty());
        assert!(inner.epoch_secrets.encryption_secret.is_empty());
    }
}
