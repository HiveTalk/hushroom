//! BIP-173 Bech32 codec with extended length limit (up to 5000 chars) for NIP-19 and `cordn1` TLVs.

const CHARSET: &[u8; 32] = b"qpzry9x8gf2tvdw0s3jn54khce6mua7l";
const MAX_LENGTH: usize = 5000;
const GENERATOR: [u32; 5] = [
    0x3b6a_57b2,
    0x2650_8e6d,
    0x1ea1_19fa,
    0x3d42_33dd,
    0x2a14_62b3,
];

fn charset_rev(b: u8) -> Option<u8> {
    CHARSET.iter().position(|&c| c == b).map(|i| i as u8)
}

fn polymod(values: &[u8]) -> u32 {
    let mut chk: u32 = 1;
    for &v in values {
        let top = chk >> 25;
        chk = ((chk & 0x01ff_ffff) << 5) ^ u32::from(v);
        for (i, &g) in GENERATOR.iter().enumerate() {
            if (top >> i) & 1 != 0 {
                chk ^= g;
            }
        }
    }
    chk
}

fn hrp_expand(hrp: &str) -> Vec<u8> {
    let bytes = hrp.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() * 2 + 1);
    for &b in bytes {
        out.push(b >> 5);
    }
    out.push(0);
    for &b in bytes {
        out.push(b & 31);
    }
    out
}

fn verify_checksum(hrp: &str, data: &[u8]) -> bool {
    let mut buf = hrp_expand(hrp);
    buf.extend_from_slice(data);
    polymod(&buf) == 1
}

fn create_checksum(hrp: &str, data: &[u8]) -> [u8; 6] {
    let mut buf = hrp_expand(hrp);
    buf.extend_from_slice(data);
    buf.extend_from_slice(&[0u8; 6]);
    let pm = polymod(&buf) ^ 1;
    let mut out = [0u8; 6];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = ((pm >> (5 * (5 - i))) & 31) as u8;
    }
    out
}

fn convert_bits(data: &[u8], from_bits: u32, to_bits: u32, pad: bool) -> Option<Vec<u8>> {
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    let mut out = Vec::with_capacity((data.len() * from_bits as usize).div_ceil(to_bits as usize));
    let maxv = (1u32 << to_bits) - 1;
    for &value in data {
        let v = u32::from(value);
        if (v >> from_bits) != 0 {
            return None;
        }
        acc = (acc << from_bits) | v;
        bits += from_bits;
        while bits >= to_bits {
            bits -= to_bits;
            out.push(((acc >> bits) & maxv) as u8);
        }
    }
    if pad {
        if bits > 0 {
            out.push(((acc << (to_bits - bits)) & maxv) as u8);
        }
    } else if bits >= from_bits || ((acc << (to_bits - bits)) & maxv) != 0 {
        return None;
    }
    Some(out)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedBech32 {
    pub hrp: String,
    pub bytes: Vec<u8>,
}

/// Decodes a BIP-173 bech32 string to its lowercase HRP and raw payload bytes.
pub fn decode_bytes(bech: &str) -> Option<DecodedBech32> {
    if bech.is_empty() || bech.len() > MAX_LENGTH {
        return None;
    }
    let mut has_lower = false;
    let mut has_upper = false;
    for &b in bech.as_bytes() {
        if !(33..=126).contains(&b) {
            return None;
        }
        if b.is_ascii_lowercase() {
            has_lower = true;
        }
        if b.is_ascii_uppercase() {
            has_upper = true;
        }
    }
    if has_lower && has_upper {
        return None;
    }
    let lower = bech.to_ascii_lowercase();
    let sep = lower.rfind('1')?;
    if sep < 1 || sep + 7 > lower.len() {
        return None;
    }
    let hrp = &lower[..sep];
    let data_str = &lower[sep + 1..];
    let mut data5 = Vec::with_capacity(data_str.len());
    for &b in data_str.as_bytes() {
        data5.push(charset_rev(b)?);
    }
    if !verify_checksum(hrp, &data5) {
        return None;
    }
    let payload5 = &data5[..data5.len() - 6];
    let bytes = convert_bits(payload5, 5, 8, false)?;
    Some(DecodedBech32 {
        hrp: hrp.to_string(),
        bytes,
    })
}

/// Encodes `bytes` with `hrp` using BIP-173 Bech32.
pub fn encode_bytes(hrp: &str, bytes: &[u8]) -> Option<String> {
    if hrp.is_empty()
        || !hrp
            .bytes()
            .all(|b| (33..=126).contains(&b) && !b.is_ascii_uppercase())
    {
        return None;
    }
    let data5 = convert_bits(bytes, 8, 5, true)?;
    let total_len = hrp.len() + 1 + data5.len() + 6;
    if total_len > MAX_LENGTH {
        return None;
    }
    let checksum = create_checksum(hrp, &data5);
    let mut out = String::with_capacity(total_len);
    out.push_str(hrp);
    out.push('1');
    for d in data5.into_iter().chain(checksum) {
        out.push(CHARSET[d as usize] as char);
    }
    Some(out)
}

pub fn decode_npub_to_hex(npub: &str) -> Option<String> {
    let decoded = decode_bytes(npub)?;
    if decoded.hrp != "npub" || decoded.bytes.len() != 32 {
        return None;
    }
    Some(hex::encode(decoded.bytes))
}

pub fn encode_npub(hex_pubkey: &str) -> Option<String> {
    let raw = hex::decode(hex_pubkey.trim()).ok()?;
    if raw.len() != 32 {
        return None;
    }
    encode_bytes("npub", &raw)
}

pub fn decode_nsec_to_bytes(nsec: &str) -> Option<[u8; 32]> {
    let decoded = decode_bytes(nsec)?;
    if decoded.hrp != "nsec" || decoded.bytes.len() != 32 {
        return None;
    }
    decoded.bytes.try_into().ok()
}

pub fn encode_nsec(secret32: &[u8; 32]) -> String {
    encode_bytes("nsec", secret32).expect("valid 32-byte nsec always fits")
}

/// Accepts `npub1...`, `nostr:npub1...` (case-insensitive), or 64-char hex (any case), returning lowercase 64-hex.
pub fn normalize_pubkey(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    let stripped = if trimmed
        .get(..6)
        .is_some_and(|p| p.eq_ignore_ascii_case("nostr:"))
    {
        trimmed[6..].trim()
    } else {
        trimmed
    };
    if stripped.len() == 64 && stripped.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Some(stripped.to_ascii_lowercase());
    }
    decode_npub_to_hex(stripped)
}

#[cfg(test)]
mod tests {
    use super::*;

    const JACK_HEX: &str = "82341f882b6eabcd2ba7f1ef90aad961cf074af15b9ef44a09f9d2a8fbfbe6a2";
    const JACK_NPUB: &str = "npub1sg6plzptd64u62a878hep2kev88swjh3tw00gjsfl8f237lmu63q0uf63m";
    const FIATJAF_HEX: &str = "3bf0c63fcb93463407af97a5e5ee64fa883d107ef9e558472c4eb9aaaefa459d";
    const FIATJAF_NPUB: &str = "npub180cvv07tjdrrgpa0j7j7tmnyl2yr6yr7l8j4s3evf6u64th6gkwsyjh6w6";
    const ZERO_HEX: &str = "0000000000000000000000000000000000000000000000000000000000000000";
    const ZERO_NPUB: &str = "npub1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqzqujme";

    #[test]
    fn known_npub_vectors() {
        assert_eq!(decode_npub_to_hex(JACK_NPUB).as_deref(), Some(JACK_HEX));
        assert_eq!(
            decode_npub_to_hex(FIATJAF_NPUB).as_deref(),
            Some(FIATJAF_HEX)
        );
        assert_eq!(decode_npub_to_hex(ZERO_NPUB).as_deref(), Some(ZERO_HEX));
        assert_eq!(
            decode_npub_to_hex(&JACK_NPUB.to_ascii_uppercase()).as_deref(),
            Some(JACK_HEX)
        );
        assert_eq!(encode_npub(JACK_HEX).as_deref(), Some(JACK_NPUB));
        assert_eq!(encode_npub(FIATJAF_HEX).as_deref(), Some(FIATJAF_NPUB));
        assert_eq!(encode_npub(ZERO_HEX).as_deref(), Some(ZERO_NPUB));
        assert_eq!(
            encode_npub("e17e5abf7b1dbd363f0ed6fbda2455609727b2555428dea251388c542cd2f03f")
                .as_deref(),
            Some("npub1u9l940mmrk7nv0cw6maa5fz4vztj0vj42s5dagj38zx9gtxj7qls94fpux")
        );
    }

    #[test]
    fn rejects_invalid_bech32() {
        let mut corrupted = JACK_NPUB.to_string();
        let last = corrupted.pop().unwrap();
        corrupted.push(if last == 'm' { 'p' } else { 'm' });
        assert!(decode_npub_to_hex(&corrupted).is_none());
        assert!(
            decode_npub_to_hex("nsec1vl029mgpspedva04g90vltkh6fvh240zqtv9k0t9af8935ke9laqsnlfe5")
                .is_none()
        );
        assert!(
            decode_npub_to_hex("Npub1sg6plzptd64u62a878hep2kev88swjh3tw00gjsfl8f237lmu63q0uf63m")
                .is_none()
        );
        assert!(decode_npub_to_hex("npub1").is_none());
        assert_eq!(
            normalize_pubkey(&format!("  {}  ", JACK_HEX.to_ascii_uppercase())).as_deref(),
            Some(JACK_HEX)
        );
        assert!(normalize_pubkey("z".repeat(64).as_str()).is_none());
    }
}
