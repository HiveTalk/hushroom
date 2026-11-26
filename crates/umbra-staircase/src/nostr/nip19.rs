//! NIP-19 TLV entities (`nprofile1`, `nevent1`, `naddr1`), `cordn1` `GroupRef`, and multi-device `ConnectionString`.

use crate::nostr::bech32;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use serde_json::json;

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionPayload {
    pub naddr: Naddr,
    pub ephemeral_private_key_hex: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupRef {
    pub gid: String,
    pub coordinator_pubkey: Option<String>,
    pub relays: Vec<String>,
}

fn push_tlv(out: &mut Vec<u8>, tag: u8, bytes: &[u8]) -> Option<()> {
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

fn parse_tlvs(bytes: &[u8]) -> Option<Vec<(u8, Vec<u8>)>> {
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

pub const TIP_OUTER_KIND: u32 = 30078;

pub fn encode_connection_string(naddr: &Naddr, ephemeral_private_key_hex: &str) -> Option<String> {
    let encoded_naddr = naddr.encode()?;
    let payload = json!({
        "naddr": encoded_naddr,
        "ephemeralPrivateKey": ephemeral_private_key_hex,
    })
    .to_string();
    Some(B64.encode(payload.as_bytes()))
}

pub fn decode_connection_string(s: &str) -> Result<ConnectionPayload, String> {
    let decoded = B64
        .decode(s.trim().as_bytes())
        .map_err(|_| "Connection string is not base64".to_string())?;
    let json_text = String::from_utf8(decoded)
        .map_err(|_| "Connection string is not UTF-8 JSON".to_string())?;
    let val: serde_json::Value = serde_json::from_str(&json_text)
        .map_err(|_| "Connection string is not JSON".to_string())?;
    let naddr_text = val
        .get("naddr")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Connection string is missing the naddr or ephemeral key".to_string())?;
    let ephem_hex = val
        .get("ephemeralPrivateKey")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Connection string is missing the naddr or ephemeral key".to_string())?;
    let naddr = Naddr::decode(naddr_text)
        .ok_or_else(|| "Connection string naddr is invalid".to_string())?;
    if naddr.kind != TIP_OUTER_KIND {
        return Err("Connection string naddr does not point at a multi-device tip".to_string());
    }
    let key_bytes = hex::decode(ephem_hex.trim())
        .map_err(|_| "Connection string ephemeral key is invalid".to_string())?;
    if key_bytes.len() != 32 {
        return Err("Connection string ephemeral key is invalid".to_string());
    }
    Ok(ConnectionPayload {
        naddr,
        ephemeral_private_key_hex: ephem_hex.trim().to_ascii_lowercase(),
    })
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
                    if g.is_empty() {
                        return None;
                    }
                    gid = Some(g);
                }
                1 => {
                    if v.len() != 32 {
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
    const GID: &str = "48ea0377-8a10-4383-9129-a928ceae0232";
    const CORDN1_FULL: &str = "cordn1qgvhwumn8ghj7un9d3shjtnrdah8getcw3mx6tn0wfnszgyjw57tuclfg0gvfgxxr469gduf9tmwnrchnnsy575x82k5uq9355qzgdpcv4snqvehxuknscf3xqkngvecxvknjvfj8ykkzwfj8p3k2ct9xqerxvsxyv7kn";
    const CORDN1_BARE: &str = "cordn1qqjrgwr9vycrxdeh95uxzvfs956rxwpn95unzv3e94snjv3cvdjkzefsxgeny0274hr";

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
    fn connection_string_round_trip() {
        let naddr = Naddr {
            kind: TIP_OUTER_KIND,
            pubkey_hex: PERSON.into(),
            identifier: "tip-d-tag".into(),
            relays: vec!["wss://relay.example".into()],
        };
        let cs = encode_connection_string(&naddr, &"1".repeat(64)).unwrap();
        let parsed = decode_connection_string(&cs).unwrap();
        assert_eq!(parsed.naddr, naddr);
        assert_eq!(parsed.ephemeral_private_key_hex, "1".repeat(64));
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
