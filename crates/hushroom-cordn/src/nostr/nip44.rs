//! NIP-44 v2 encrypted payloads, plus nostr-tools >= 2.23.9 extended length prefix (>= 65536 bytes).

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use chacha20::ChaCha20;
use chacha20::cipher::{KeyIvInit, StreamCipher};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use k256::{PublicKey, SecretKey};
use rand::RngCore;
use sha2::Sha256;
use thiserror::Error;

type HmacSha256 = Hmac<Sha256>;

pub const EXTENDED_PREFIX_THRESHOLD: usize = 65_536;
pub const MAX_PLAINTEXT_STANDARD: usize = 65_535;
/// Ceiling for extended NIP-44 payloads (MultiDevice documents / ContextVM RPC);
/// strictly smaller than the 10_000_000 vector in `nip44.vectors.json`.
pub const MAX_PLAINTEXT_EXTENDED: usize = 4 * 1024 * 1024;
const MIN_PLAINTEXT_SIZE: usize = 1;
const MIN_PAYLOAD_B64_LEN: usize = 132;

#[derive(Debug, Error)]
pub enum Nip44Error {
    #[error("invalid secret key or peer public key")]
    InvalidKey,
    #[error("plaintext size {0} out of bounds")]
    InvalidPlaintextSize(usize),
    #[error("invalid nonce length")]
    InvalidNonce,
    #[error("invalid payload encoding")]
    InvalidEncoding,
    #[error("unknown encryption version {0}")]
    UnsupportedVersion(u8),
    #[error("invalid MAC")]
    InvalidMac,
    #[error("invalid padding")]
    InvalidPadding,
    #[error("invalid UTF-8 plaintext")]
    InvalidUtf8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageKeys {
    pub chacha_key: [u8; 32],
    pub chacha_nonce: [u8; 12],
    pub hmac_key: [u8; 32],
}

/// Derives the 32-byte NIP-44 v2 conversation key from `seckey32` and x-only `pubkey32`.
pub fn conversation_key(seckey32: &[u8], pubkey32: &[u8]) -> Result<[u8; 32], Nip44Error> {
    if seckey32.len() != 32 || pubkey32.len() != 32 {
        return Err(Nip44Error::InvalidKey);
    }
    let sk = SecretKey::from_slice(seckey32).map_err(|_| Nip44Error::InvalidKey)?;
    let mut compressed = [0u8; 33];
    compressed[0] = 0x02;
    compressed[1..].copy_from_slice(pubkey32);
    let pk = PublicKey::from_sec1_bytes(&compressed).map_err(|_| Nip44Error::InvalidKey)?;
    let shared = k256::ecdh::diffie_hellman(sk.to_nonzero_scalar(), pk.as_affine());
    let (prk, _) = Hkdf::<Sha256>::extract(Some(b"nip44-v2"), shared.raw_secret_bytes().as_slice());
    let mut out = [0u8; 32];
    out.copy_from_slice(prk.as_slice());
    Ok(out)
}

/// Derives `(chacha_key[32], chacha_nonce[12], hmac_key[32])` from `conversation_key[32]` and `nonce[32]`.
pub fn message_keys(conversation_key: &[u8], nonce: &[u8]) -> Result<MessageKeys, Nip44Error> {
    if conversation_key.len() != 32 {
        return Err(Nip44Error::InvalidKey);
    }
    if nonce.len() != 32 {
        return Err(Nip44Error::InvalidNonce);
    }
    let hk = Hkdf::<Sha256>::from_prk(conversation_key).map_err(|_| Nip44Error::InvalidKey)?;
    let mut okm = [0u8; 76];
    hk.expand(nonce, &mut okm)
        .map_err(|_| Nip44Error::InvalidKey)?;
    let mut chacha_key = [0u8; 32];
    let mut chacha_nonce = [0u8; 12];
    let mut hmac_key = [0u8; 32];
    chacha_key.copy_from_slice(&okm[..32]);
    chacha_nonce.copy_from_slice(&okm[32..44]);
    hmac_key.copy_from_slice(&okm[44..76]);
    Ok(MessageKeys {
        chacha_key,
        chacha_nonce,
        hmac_key,
    })
}

pub fn calc_padded_len(unpadded_len: usize) -> Result<usize, Nip44Error> {
    if !(MIN_PLAINTEXT_SIZE..=MAX_PLAINTEXT_EXTENDED).contains(&unpadded_len) {
        return Err(Nip44Error::InvalidPlaintextSize(unpadded_len));
    }
    if unpadded_len <= 32 {
        return Ok(32);
    }
    let next_power = (unpadded_len - 1).next_power_of_two();
    let chunk = if next_power <= 256 {
        32
    } else {
        next_power / 8
    };
    Ok(chunk * (((unpadded_len - 1) / chunk) + 1))
}

fn pad(plaintext: &[u8]) -> Result<Vec<u8>, Nip44Error> {
    let len = plaintext.len();
    if !(MIN_PLAINTEXT_SIZE..=MAX_PLAINTEXT_EXTENDED).contains(&len) {
        return Err(Nip44Error::InvalidPlaintextSize(len));
    }
    let padded_len = calc_padded_len(len)?;
    let header_len = if len < EXTENDED_PREFIX_THRESHOLD {
        2
    } else {
        6
    };
    let mut out = vec![0u8; header_len + padded_len];
    if len < EXTENDED_PREFIX_THRESHOLD {
        out[..2].copy_from_slice(&(len as u16).to_be_bytes());
    } else {
        out[0] = 0;
        out[1] = 0;
        out[2..6].copy_from_slice(&(len as u32).to_be_bytes());
    }
    out[header_len..header_len + len].copy_from_slice(plaintext);
    Ok(out)
}

fn unpad(padded: &[u8]) -> Result<&[u8], Nip44Error> {
    if padded.len() < 2 + 32 {
        return Err(Nip44Error::InvalidPadding);
    }
    let prefix = u16::from_be_bytes([padded[0], padded[1]]) as usize;
    let (header_len, unpadded_len) = if prefix == 0 {
        if padded.len() < 6 {
            return Err(Nip44Error::InvalidPadding);
        }
        let ext_len = u32::from_be_bytes([padded[2], padded[3], padded[4], padded[5]]) as usize;
        if !(EXTENDED_PREFIX_THRESHOLD..=MAX_PLAINTEXT_EXTENDED).contains(&ext_len) {
            return Err(Nip44Error::InvalidPadding);
        }
        (6, ext_len)
    } else {
        if !(MIN_PLAINTEXT_SIZE..=MAX_PLAINTEXT_STANDARD).contains(&prefix) {
            return Err(Nip44Error::InvalidPadding);
        }
        (2, prefix)
    };
    let expected = header_len + calc_padded_len(unpadded_len)?;
    if padded.len() != expected {
        return Err(Nip44Error::InvalidPadding);
    }
    Ok(&padded[header_len..header_len + unpadded_len])
}

fn hmac_aad(key: &[u8; 32], message: &[u8], aad: &[u8]) -> [u8; 32] {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC key size is valid");
    mac.update(aad);
    mac.update(message);
    let result = mac.finalize().into_bytes();
    let mut out = [0u8; 32];
    out.copy_from_slice(result.as_slice());
    out
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn encrypt(plaintext: &str, conversation_key: &[u8]) -> Result<String, Nip44Error> {
    let mut nonce = [0u8; 32];
    rand::rng().fill_bytes(&mut nonce);
    encrypt_with_nonce(plaintext, conversation_key, &nonce)
}

pub fn encrypt_with_nonce(
    plaintext: &str,
    conversation_key: &[u8],
    nonce: &[u8],
) -> Result<String, Nip44Error> {
    if conversation_key.len() != 32 {
        return Err(Nip44Error::InvalidKey);
    }
    if nonce.len() != 32 {
        return Err(Nip44Error::InvalidNonce);
    }
    let keys = message_keys(conversation_key, nonce)?;
    let mut buf = pad(plaintext.as_bytes())?;
    let mut cipher = ChaCha20::new((&keys.chacha_key).into(), (&keys.chacha_nonce).into());
    cipher.apply_keystream(&mut buf);
    let mac = hmac_aad(&keys.hmac_key, &buf, nonce);

    let mut raw = Vec::with_capacity(1 + 32 + buf.len() + 32);
    raw.push(2u8);
    raw.extend_from_slice(nonce);
    raw.extend_from_slice(&buf);
    raw.extend_from_slice(&mac);
    Ok(B64.encode(&raw))
}

pub fn decrypt(payload: &str, conversation_key: &[u8]) -> Result<String, Nip44Error> {
    if conversation_key.len() != 32 {
        return Err(Nip44Error::InvalidKey);
    }
    if payload.starts_with('#') {
        return Err(Nip44Error::UnsupportedVersion(0));
    }
    let bytes = B64
        .decode(payload.as_bytes())
        .map_err(|_| Nip44Error::InvalidEncoding)?;
    if payload.len() < MIN_PAYLOAD_B64_LEN {
        return Err(Nip44Error::InvalidEncoding);
    }
    if bytes.is_empty() {
        return Err(Nip44Error::InvalidEncoding);
    }
    if bytes[0] != 2 {
        return Err(Nip44Error::UnsupportedVersion(bytes[0]));
    }
    if bytes.len() < 1 + 32 + 34 + 32 {
        return Err(Nip44Error::InvalidEncoding);
    }
    let nonce = &bytes[1..33];
    let ciphertext = &bytes[33..bytes.len() - 32];
    let mac = &bytes[bytes.len() - 32..];

    let keys = message_keys(conversation_key, nonce)?;
    let expected_mac = hmac_aad(&keys.hmac_key, ciphertext, nonce);
    if !constant_time_eq(&expected_mac, mac) {
        return Err(Nip44Error::InvalidMac);
    }
    let mut plain_padded = ciphertext.to_vec();
    let mut cipher = ChaCha20::new((&keys.chacha_key).into(), (&keys.chacha_nonce).into());
    cipher.apply_keystream(&mut plain_padded);
    let unpadded = unpad(&plain_padded)?;
    let text = std::str::from_utf8(unpadded).map_err(|_| Nip44Error::InvalidUtf8)?;
    Ok(text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nostr::keys;
    use serde_json::Value;
    use sha2::Digest;

    #[test]
    fn paulmillr_nip44_vectors() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/nip44.vectors.json"
        );
        let text = std::fs::read_to_string(path).expect("nip44.vectors.json missing");
        let root: Value = serde_json::from_str(&text).unwrap();
        let v2 = &root["v2"];
        let valid = &v2["valid"];
        let invalid = &v2["invalid"];

        for case in valid["get_conversation_key"].as_array().unwrap() {
            let sec1 = hex::decode(case["sec1"].as_str().unwrap()).unwrap();
            let pub2 = hex::decode(case["pub2"].as_str().unwrap()).unwrap();
            let expected = hex::decode(case["conversation_key"].as_str().unwrap()).unwrap();
            assert_eq!(conversation_key(&sec1, &pub2).unwrap().to_vec(), expected);
        }

        let mk_sec = &valid["get_message_keys"];
        let conv_key = hex::decode(mk_sec["conversation_key"].as_str().unwrap()).unwrap();
        for case in mk_sec["keys"].as_array().unwrap() {
            let nonce = hex::decode(case["nonce"].as_str().unwrap()).unwrap();
            let mk = message_keys(&conv_key, &nonce).unwrap();
            assert_eq!(
                hex::encode(mk.chacha_key),
                case["chacha_key"].as_str().unwrap()
            );
            assert_eq!(
                hex::encode(mk.chacha_nonce),
                case["chacha_nonce"].as_str().unwrap()
            );
            assert_eq!(hex::encode(mk.hmac_key), case["hmac_key"].as_str().unwrap());
        }

        for pair in valid["calc_padded_len"].as_array().unwrap() {
            let arr = pair.as_array().unwrap();
            let unpadded = arr[0].as_u64().unwrap() as usize;
            let padded = arr[1].as_u64().unwrap() as usize;
            assert_eq!(calc_padded_len(unpadded).unwrap(), padded);
        }

        for case in valid["encrypt_decrypt"].as_array().unwrap() {
            let sec1 = hex::decode(case["sec1"].as_str().unwrap()).unwrap();
            let sec2: [u8; 32] = hex::decode(case["sec2"].as_str().unwrap())
                .unwrap()
                .try_into()
                .unwrap();
            let conv = hex::decode(case["conversation_key"].as_str().unwrap()).unwrap();
            let pub2 = keys::derive_pubkey(&sec2).unwrap();
            assert_eq!(conversation_key(&sec1, &pub2).unwrap().to_vec(), conv);

            let plaintext = case["plaintext"].as_str().unwrap();
            let nonce = hex::decode(case["nonce"].as_str().unwrap()).unwrap();
            let payload = encrypt_with_nonce(plaintext, &conv, &nonce).unwrap();
            assert_eq!(payload, case["payload"].as_str().unwrap());
            assert_eq!(decrypt(&payload, &conv).unwrap(), plaintext);
        }

        for case in valid["encrypt_decrypt_long_msg"].as_array().unwrap() {
            let conv = hex::decode(case["conversation_key"].as_str().unwrap()).unwrap();
            let plaintext = case["pattern"]
                .as_str()
                .unwrap()
                .repeat(case["repeat"].as_u64().unwrap() as usize);
            let p_sha = hex::encode(Sha256::digest(plaintext.as_bytes()));
            assert_eq!(p_sha, case["plaintext_sha256"].as_str().unwrap());
            let nonce = hex::decode(case["nonce"].as_str().unwrap()).unwrap();
            let payload = encrypt_with_nonce(&plaintext, &conv, &nonce).unwrap();
            let payload_sha = hex::encode(Sha256::digest(payload.as_bytes()));
            assert_eq!(payload_sha, case["payload_sha256"].as_str().unwrap());
            assert_eq!(decrypt(&payload, &conv).unwrap(), plaintext);
        }

        for case in invalid["decrypt"].as_array().unwrap() {
            let conv = hex::decode(case["conversation_key"].as_str().unwrap()).unwrap();
            let payload = case["payload"].as_str().unwrap();
            assert!(
                decrypt(payload, &conv).is_err(),
                "expected failure for {:?}",
                case["note"]
            );
        }

        for case in invalid["get_conversation_key"].as_array().unwrap() {
            let sec1 = hex::decode(case["sec1"].as_str().unwrap()).unwrap();
            let pub2 = hex::decode(case["pub2"].as_str().unwrap()).unwrap();
            assert!(
                conversation_key(&sec1, &pub2).is_err(),
                "expected invalid conversation_key for {:?}",
                case["note"]
            );
        }

        let dummy_conv = [1u8; 32];
        let dummy_nonce = [2u8; 32];
        for len_val in invalid["encrypt_msg_lengths"].as_array().unwrap() {
            let len = len_val.as_u64().unwrap() as usize;
            let text = "a".repeat(len);
            if (EXTENDED_PREFIX_THRESHOLD..=MAX_PLAINTEXT_EXTENDED).contains(&len) {
                let payload = encrypt_with_nonce(&text, &dummy_conv, &dummy_nonce).unwrap();
                assert_eq!(decrypt(&payload, &dummy_conv).unwrap().len(), len);
            } else {
                assert!(encrypt_with_nonce(&text, &dummy_conv, &dummy_nonce).is_err());
            }
        }
    }
}
