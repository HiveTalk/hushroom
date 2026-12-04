//! NIP-19 TLV entities (`nprofile1`, `nevent1`, `naddr1`) and `note1`.

use crate::nostr::bech32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Nprofile {
    pub pubkey_hex: String,
    pub relays: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventRef {
    pub id_hex: String,
    pub relays: Vec<String>,
    pub author_hex: Option<String>,
    pub kind: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Naddr {
    pub kind: u32,
    pub pubkey_hex: String,
    pub identifier: String,
    pub relays: Vec<String>,
}

pub(crate) fn push_tlv(out: &mut Vec<u8>, tag: u8, bytes: &[u8]) -> Option<()> {
    let len = u8::try_from(bytes.len()).ok()?;
    out.push(tag);
    out.push(len);
    out.extend_from_slice(bytes);
    Some(())
}

pub fn strip_nostr_prefix(s: &str) -> &str {
    let t = s.trim();
    if t.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("nostr:")) {
        t[6..].trim()
    } else {
        t
    }
}

pub fn encode_note(event_id_hex: &str) -> Option<String> {
    let raw = hex::decode(event_id_hex.trim()).ok()?;
    if raw.len() != 32 {
        return None;
    }
    bech32::encode_bytes("note", &raw)
}

pub fn decode_note(bech: &str) -> Option<String> {
    let dec = bech32::decode_bytes(strip_nostr_prefix(bech))?;
    if dec.hrp != "note" || dec.bytes.len() != 32 {
        return None;
    }
    Some(hex::encode(dec.bytes))
}

pub(crate) fn parse_tlvs(bytes: &[u8]) -> Option<Vec<(u8, Vec<u8>)>> {
    let mut i = 0;
    let mut out = Vec::new();
    while i < bytes.len() {
        if i + 2 > bytes.len() {
            return None;
        }
        let t = bytes[i];
        let l = bytes[i + 1] as usize;
        i += 2;
        if i + l > bytes.len() {
            return None;
        }
        out.push((t, bytes[i..i + l].to_vec()));
        i += l;
    }
    Some(out)
}

impl Nprofile {
    pub fn encode(&self) -> Option<String> {
        let pk = hex::decode(self.pubkey_hex.trim()).ok()?;
        if pk.len() != 32 {
            return None;
        }
        let mut out = Vec::new();
        for r in &self.relays {
            push_tlv(&mut out, 1, r.as_bytes())?;
        }
        push_tlv(&mut out, 0, &pk)?;
        bech32::encode_bytes("nprofile", &out)
    }

    pub fn decode(s: &str) -> Option<Self> {
        let dec = bech32::decode_bytes(strip_nostr_prefix(s))?;
        if dec.hrp != "nprofile" {
            return None;
        }
        let mut pubkey_hex: Option<String> = None;
        let mut relays = Vec::new();
        for (t, v) in parse_tlvs(&dec.bytes)? {
            match t {
                0 => {
                    if v.len() != 32 {
                        return None;
                    }
                    pubkey_hex = Some(hex::encode(v));
                }
                1 => {
                    let u = String::from_utf8(v).ok()?;
                    relays.push(u);
                }
                _ => {}
            }
        }
        Some(Self {
            pubkey_hex: pubkey_hex?,
            relays,
        })
    }
}

impl EventRef {
    pub fn encode(&self) -> Option<String> {
        let id = hex::decode(self.id_hex.trim()).ok()?;
        if id.len() != 32 {
            return None;
        }
        let mut out = Vec::new();
        push_tlv(&mut out, 0, &id)?;
        for r in &self.relays {
            push_tlv(&mut out, 1, r.as_bytes())?;
        }
        if let Some(author) = &self.author_hex {
            let pk = hex::decode(author.trim()).ok()?;
            if pk.len() != 32 {
                return None;
            }
            push_tlv(&mut out, 2, &pk)?;
        }
        if let Some(kind) = self.kind {
            push_tlv(&mut out, 3, &kind.to_be_bytes())?;
        }
        bech32::encode_bytes("nevent", &out)
    }

    pub fn decode(s: &str) -> Option<Self> {
        let dec = bech32::decode_bytes(strip_nostr_prefix(s))?;
        if dec.hrp != "nevent" {
            return None;
        }
        let mut id_hex: Option<String> = None;
        let mut relays = Vec::new();
        let mut author_hex: Option<String> = None;
        let mut kind: Option<u32> = None;
        for (t, v) in parse_tlvs(&dec.bytes)? {
            match t {
                0 => {
                    if v.len() != 32 {
                        return None;
                    }
                    id_hex = Some(hex::encode(v));
                }
                1 => relays.push(String::from_utf8(v).ok()?),
                2 => {
                    if v.len() != 32 {
                        return None;
                    }
                    author_hex = Some(hex::encode(v));
                }
                3 => {
                    if v.len() == 4 {
                        kind = Some(u32::from_be_bytes(v.try_into().ok()?));
                    }
                }
                _ => {}
            }
        }
        Some(Self {
            id_hex: id_hex?,
            relays,
            author_hex,
            kind,
        })
    }
}

impl Naddr {
    pub fn encode(&self) -> Option<String> {
        let pk = hex::decode(self.pubkey_hex.trim()).ok()?;
        if pk.len() != 32 {
            return None;
        }
        let mut out = Vec::new();
        push_tlv(&mut out, 0, self.identifier.as_bytes())?;
        for r in &self.relays {
            push_tlv(&mut out, 1, r.as_bytes())?;
        }
        push_tlv(&mut out, 2, &pk)?;
        push_tlv(&mut out, 3, &self.kind.to_be_bytes())?;
        bech32::encode_bytes("naddr", &out)
    }

    pub fn decode(s: &str) -> Option<Self> {
        let dec = bech32::decode_bytes(strip_nostr_prefix(s))?;
        if dec.hrp != "naddr" {
            return None;
        }
        let mut identifier: Option<String> = None;
        let mut relays = Vec::new();
        let mut pubkey_hex: Option<String> = None;
        let mut kind: Option<u32> = None;
        for (t, v) in parse_tlvs(&dec.bytes)? {
            match t {
                0 => identifier = Some(String::from_utf8(v).ok()?),
                1 => relays.push(String::from_utf8(v).ok()?),
                2 => {
                    if v.len() != 32 {
                        return None;
                    }
                    pubkey_hex = Some(hex::encode(v));
                }
                3 => {
                    if v.len() == 4 {
                        kind = Some(u32::from_be_bytes(v.try_into().ok()?));
                    }
                }
                _ => {}
            }
        }
        Some(Self {
            kind: kind?,
            pubkey_hex: pubkey_hex?,
            identifier: identifier?,
            relays,
        })
    }
}

/// Parses an `npub1...`, `nprofile1...`, `nostr:...` (case-insensitive), or 64-char hex key,
/// returning `(pubkey_hex, relays)`.
pub fn parse_pubkey_or_nprofile(s: &str) -> Option<(String, Vec<String>)> {
    let trimmed = strip_nostr_prefix(s);
    if let Some(np) = Nprofile::decode(trimmed) {
        return Some((np.pubkey_hex, np.relays));
    }
    bech32::normalize_pubkey(trimmed).map(|pk| (pk, Vec::new()))
}

/// Alias for parsing any Nostr user target (`npub1`, `nprofile1`, `nostr:`, or 64-hex)
/// into `(pubkey_hex, relay_hints)`.
pub fn parse_user_target(s: &str) -> Option<(String, Vec<String>)> {
    parse_pubkey_or_nprofile(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    const COORD: &str = "92753cbe63e943d0c4a0c61d745437892af6e98f179ce04a7a863aad4e00b1a5";
    const PERSON: &str = "3bf0c63fcb93463407af97a5e5ee64fa883d107ef9e558472c4eb9aaaefa459d";
    const NPROFILE_COORD: &str = "nprofile1qyvhwumn8ghj7un9d3shjtnrdah8getcw3mx6tn0wfnszxnhwden5te0wfjkcctexghxxmmww3jhsarkd5hx7un8qyt8wumn8ghj7un9d3shjtnswf5k6ctv9ehx2aqqyzf82097v05585xy5rrp6az5x7yj4ahf3uteecz202rr4t2wqzc62grehpz";
    const NPROFILE_NO_RELAY: &str = "nprofile1qqsfyafuhe37js7scjsvv8t52smcj2hkax83088qffagvw4dfcqtrfg8rrlhn";
    #[test]
    fn nprofile_matches_cordn_web() {
        let relays = vec![
            "wss://relay.contextvm.org".into(),
            "wss://relay2.contextvm.org".into(),
            "wss://relay.primal.net".into(),
        ];
        assert_eq!(
            Nprofile {
                pubkey_hex: COORD.into(),
                relays: relays.clone()
            }
            .encode()
            .as_deref(),
            Some(NPROFILE_COORD)
        );
        assert_eq!(
            Nprofile {
                pubkey_hex: COORD.into(),
                relays: vec![]
            }
            .encode()
            .as_deref(),
            Some(NPROFILE_NO_RELAY)
        );
        assert_eq!(
            Nprofile::decode(NPROFILE_COORD),
            Some(Nprofile {
                pubkey_hex: COORD.into(),
                relays
            })
        );
        assert_eq!(
            Nprofile::decode(&NPROFILE_COORD.to_ascii_uppercase())
                .map(|p| p.pubkey_hex)
                .as_deref(),
            Some(COORD)
        );
    }

    #[test]
    fn note_and_mixed_case_nostr_prefix_round_trips() {
        let event_id = "ab".repeat(32);
        let note = encode_note(&event_id).unwrap();
        assert!(note.starts_with("note1"));
        assert_eq!(decode_note(&note).as_deref(), Some(event_id.as_str()));
        assert_eq!(
            decode_note(&format!("NoStR:{note}")).as_deref(),
            Some(event_id.as_str())
        );
        assert_eq!(
            decode_note(&note.to_ascii_uppercase()).as_deref(),
            Some(event_id.as_str())
        );
        // Rejects npub when decoding note
        let npub = bech32::encode_npub(PERSON).unwrap();
        assert!(decode_note(&npub).is_none());

        // Mixed-case nostr: for npub & nprofile
        let (pk1, r1) = parse_user_target(&format!("NoStR:{npub}")).unwrap();
        assert_eq!(pk1, PERSON);
        assert!(r1.is_empty());

        let (pk2, r2) = parse_user_target(&format!("nOsTr:{NPROFILE_COORD}")).unwrap();
        assert_eq!(pk2, COORD);
        assert_eq!(r2.len(), 3);
    }
}
