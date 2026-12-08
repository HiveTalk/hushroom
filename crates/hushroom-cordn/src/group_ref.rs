//! The `cordn1` group reference: a group id with, optionally, the coordinator that
//! serves it and relays to reach that coordinator, bech32-encoded as `@cordn/core` does.

use crate::nostr::bech32;
use crate::nostr::nip19::{parse_tlvs, push_tlv, strip_nostr_prefix};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupRef {
    pub gid: String,
    pub coordinator_pubkey: Option<String>,
    pub relays: Vec<String>,
}

impl GroupRef {
    pub fn bare(gid: impl Into<String>) -> Self {
        Self {
            gid: gid.into(),
            coordinator_pubkey: None,
            relays: Vec::new(),
        }
    }

    pub fn new(
        gid: impl Into<String>,
        coordinator_pubkey: Option<String>,
        relays: Vec<String>,
    ) -> Self {
        Self {
            gid: gid.into(),
            coordinator_pubkey: coordinator_pubkey.map(|p| p.trim().to_ascii_lowercase()),
            relays,
        }
    }

    /// TLV order matches `@cordn/core` `encodeGroupRef`: descending `2` (relays), `1` (coordinator 32B), `0` (gid).
    pub fn encode(&self) -> Option<String> {
        if self.gid.is_empty() {
            return None;
        }
        if !self.relays.is_empty() && self.coordinator_pubkey.is_none() {
            return None;
        }
        let mut out = Vec::new();
        for r in &self.relays {
            push_tlv(&mut out, 2, r.as_bytes())?;
        }
        if let Some(coord) = &self.coordinator_pubkey {
            let pk = hex::decode(coord.trim()).ok()?;
            if pk.len() != 32 {
                return None;
            }
            push_tlv(&mut out, 1, &pk)?;
        }
        push_tlv(&mut out, 0, self.gid.as_bytes())?;
        bech32::encode_bytes("cordn", &out)
    }

    /// Reads a reference by the rules of the Cordn group reference spec,
    /// section 5: one group id, at most one coordinator, and a relay only
    /// beside a coordinator. Types it does not know are passed over.
    pub fn decode(s: &str) -> Option<Self> {
        let dec = bech32::decode_bytes(strip_nostr_prefix(s))?;
        if dec.hrp != "cordn" {
            return None;
        }
        let mut gid: Option<String> = None;
        let mut coordinator_pubkey: Option<String> = None;
        let mut relays = Vec::new();
        for (t, v) in parse_tlvs(&dec.bytes)? {
            match t {
                0 => {
                    let g = String::from_utf8(v).ok()?;
                    if g.is_empty() || gid.is_some() {
                        return None;
                    }
                    gid = Some(g);
                }
                1 => {
                    if v.len() != 32 || coordinator_pubkey.is_some() {
                        return None;
                    }
                    coordinator_pubkey = Some(hex::encode(v));
                }
                2 => relays.push(String::from_utf8(v).ok()?),
                _ => {}
            }
        }
        let gid = gid?;
        if !relays.is_empty() && coordinator_pubkey.is_none() {
            return None;
        }
        Some(Self {
            gid,
            coordinator_pubkey,
            relays,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COORD: &str = "92753cbe63e943d0c4a0c61d745437892af6e98f179ce04a7a863aad4e00b1a5";
    const GID: &str = "48ea0377-8a10-4383-9129-a928ceae0232";
    const CORDN1_FULL: &str = "cordn1qgvhwumn8ghj7un9d3shjtnrdah8getcw3mx6tn0wfnszgyjw57tuclfg0gvfgxxr469gduf9tmwnrchnnsy575x82k5uq9355qzgdpcv4snqvehxuknscf3xqkngvecxvknjvfj8ykkzwfj8p3k2ct9xqerxvsxyv7kn";
    const CORDN1_BARE: &str =
        "cordn1qqjrgwr9vycrxdeh95uxzvfs956rxwpn95unzv3e94snjv3cvdjkzefsxgeny0274hr";

    #[test]
    fn group_ref_matches_cordn_core() {
        let full = GroupRef::new(
            GID,
            Some(COORD.into()),
            vec!["wss://relay.contextvm.org".into()],
        );
        assert_eq!(full.encode().as_deref(), Some(CORDN1_FULL));
        assert_eq!(GroupRef::bare(GID).encode().as_deref(), Some(CORDN1_BARE));
        assert_eq!(GroupRef::decode(CORDN1_FULL), Some(full));
        assert_eq!(GroupRef::decode(CORDN1_BARE), Some(GroupRef::bare(GID)));
        // Rejects relays without coordinator
        let bad = bech32::encode_bytes("cordn", &[2, 3, b'w', b's', b's', 0, 1, b'g']).unwrap();
        assert!(GroupRef::decode(&bad).is_none());
    }

    #[test]
    fn a_reference_that_names_its_group_or_coordinator_twice_is_refused() {
        let encoded = |bytes: &[u8]| bech32::encode_bytes("cordn", bytes).unwrap();
        let one = encoded(&[0, 1, b'g']);
        assert_eq!(GroupRef::decode(&one), Some(GroupRef::bare("g")));
        let two_groups = encoded(&[0, 1, b'g', 0, 1, b'h']);
        assert_eq!(GroupRef::decode(&two_groups), None);

        let mut coordinator = vec![1, 32];
        coordinator.extend([7u8; 32]);
        let mut once = coordinator.clone();
        once.extend([0, 1, b'g']);
        assert!(GroupRef::decode(&encoded(&once)).is_some());
        let mut twice = coordinator.clone();
        twice.extend(&coordinator);
        twice.extend([0, 1, b'g']);
        assert_eq!(GroupRef::decode(&encoded(&twice)), None);

        // A type this version does not know is passed over.
        let unknown = encoded(&[9, 2, 1, 2, 0, 1, b'g']);
        assert_eq!(GroupRef::decode(&unknown), Some(GroupRef::bare("g")));
    }
}
