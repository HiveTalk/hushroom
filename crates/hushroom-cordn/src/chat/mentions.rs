//! NIP-27 mentions (`@label` -> `nostr:npub1...` + `p` tags) matching `Mentions.kt`.

use crate::nostr::bech32::encode_npub;
use crate::nostr::nip19::parse_pubkey_or_nprofile;
use std::collections::{BTreeMap, HashSet};

const BECH32_DATA_CHARS: &str = "023456789acdefghjklmnpqrstuvwxyz";
const CLOSERS: &str = ".,!?;:)]}\"'";

fn is_bech32_data(ch: char) -> bool {
    BECH32_DATA_CHARS.contains(ch)
}

fn ends_label(ch: char) -> bool {
    ch.is_whitespace() || CLOSERS.contains(ch)
}

/// Extract `npub1...` and `nprofile1...` pubkeys referenced in `content`, preserving order.
pub fn pubkeys_in(content: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let bytes = content.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let rem = &content[i..];
        let after_prefix = if rem
            .get(..6)
            .is_some_and(|p| p.eq_ignore_ascii_case("nostr:"))
        {
            &rem[6..]
        } else {
            rem
        };
        if after_prefix.starts_with("npub1") && after_prefix.len() >= 63 {
            let candidate = &after_prefix[..63];
            if candidate[5..].chars().all(is_bech32_data)
                && let Some((pk, _)) = parse_pubkey_or_nprofile(candidate)
                && seen.insert(pk.clone())
            {
                out.push(pk);
                let step = rem.len() - after_prefix.len() + 63;
                i += step;
                continue;
            }
        } else if let Some(body) = after_prefix.strip_prefix("nprofile1") {
            let data_len = body
                .bytes()
                .take_while(|b| is_bech32_data(*b as char))
                .count();
            if data_len > 0 {
                let candidate = &after_prefix[..9 + data_len];
                if let Some((pk, _)) = parse_pubkey_or_nprofile(candidate)
                    && seen.insert(pk.clone())
                {
                    out.push(pk);
                    let step = rem.len() - after_prefix.len() + 9 + data_len;
                    i += step;
                    continue;
                }
            }
        }
        // Advance to next UTF-8 char boundary.
        let ch_len = rem.chars().next().map_or(1, char::len_utf8);
        i += ch_len;
    }
    out
}

/// Replace chosen `@label` mentions (longest label first, word-bounded) with `nostr:npub1...`.
pub fn serialize(content: &str, chosen: &BTreeMap<String, String>) -> String {
    let mut entries: Vec<(&str, &str)> = chosen
        .iter()
        .filter(|(label, _)| !label.trim().is_empty())
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.0.len()));

    let mut out = content.to_string();
    for (label, hex_pk) in entries {
        let Some(npub) = encode_npub(&hex_pk.to_ascii_lowercase()) else {
            continue;
        };
        let target = format!("@{label}");
        let mut next = String::with_capacity(out.len());
        let mut idx = 0;
        while let Some(pos) = out[idx..].find(&target) {
            let abs = idx + pos;
            let before_ok = abs == 0
                || out[..abs]
                    .chars()
                    .next_back()
                    .is_some_and(|c| !c.is_alphanumeric());
            let end = abs + target.len();
            let after_ok = end == out.len()
                || out[end..]
                    .chars()
                    .next()
                    .is_some_and(ends_label);
            if before_ok && after_ok {
                next.push_str(&out[idx..abs]);
                next.push_str("nostr:");
                next.push_str(&npub);
                idx = end;
            } else {
                next.push_str(&out[idx..abs + 1]);
                idx = abs + 1;
            }
        }
        next.push_str(&out[idx..]);
        out = next;
    }
    out
}
