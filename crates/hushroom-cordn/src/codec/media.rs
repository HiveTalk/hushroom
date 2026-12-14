//! `cordn-em-v1` encrypted media cipher (`spec/applications/encrypted-media.md` §3).
//!
//! - `key`: 32-byte `MLS-Exporter("cordn", "encrypted-media", 32)` of the carrying message's epoch
//! - `aad`: `utf8(mime) || 0x00 || utf8(filename) || 0x00 || sha256(plaintext)`
//! - `blob`: `ChaCha20-Poly1305(key, nonce, aad).encrypt(plaintext)` — nonce travels in `imeta` `n` tag, NOT prepended to `blob`!

use crate::codec::imeta::MediaReference;
use chacha20::ChaCha20;
use chacha20::cipher::{KeyIvInit, StreamCipher, StreamCipherSeek};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use poly1305::Poly1305;
use poly1305::universal_hash::UniversalHash;
use rand::RngCore;
use sha2::{Digest, Sha256};
use thiserror::Error;
use zeroize::Zeroize;

pub const MEDIA_VERSION: &str = "cordn-em-v1";
pub const NONCE_BYTES: usize = 12;
pub const TAG_BYTES: usize = 16;

#[derive(Debug, Error)]
pub enum MediaCipherError {
    #[error("invalid media key: expected 32 bytes")]
    InvalidKey,
    #[error("invalid media nonce: expected 12 bytes")]
    InvalidNonce,
    #[error("invalid media hash: expected 32 bytes")]
    InvalidHash,
    #[error("unsupported encrypted media version: {0}")]
    UnsupportedVersion(String),
    #[error("invalid media nonce hex")]
    InvalidNonceHex,
    #[error("invalid media hash hex")]
    InvalidHashHex,
    #[error("encrypted media authentication failed")]
    AuthenticationFailed,
    #[error("encrypted media integrity check failed (plaintext hash mismatch)")]
    PlaintextHashMismatch,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncryptedMedia {
    pub blob: Vec<u8>,
    pub nonce: [u8; NONCE_BYTES],
    pub plaintext_hash: [u8; 32],
}

impl EncryptedMedia {
    pub fn nonce_hex(&self) -> String {
        hex::encode(self.nonce)
    }

    pub fn plaintext_hash_hex(&self) -> String {
        hex::encode(self.plaintext_hash)
    }

    /// Content-store address: SHA-256 of ciphertext+tag (`blob`).
    pub fn blob_address_hex(&self) -> String {
        hex::encode(blob_address(&self.blob))
    }
}

pub fn aad(mime: &str, filename: &str, plaintext_hash: &[u8; 32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(mime.len() + 1 + filename.len() + 1 + 32);
    out.extend_from_slice(mime.as_bytes());
    out.push(0);
    out.extend_from_slice(filename.as_bytes());
    out.push(0);
    out.extend_from_slice(plaintext_hash);
    out
}

pub fn blob_address(blob: &[u8]) -> [u8; 32] {
    Sha256::digest(blob).into()
}

pub fn encrypt(
    key32: &[u8],
    plaintext: &[u8],
    mime: &str,
    filename: &str,
) -> Result<EncryptedMedia, MediaCipherError> {
    let mut nonce = [0u8; NONCE_BYTES];
    rand::rng().fill_bytes(&mut nonce);
    encrypt_with_nonce(key32, plaintext, mime, filename, nonce)
}

pub fn encrypt_with_nonce(
    key32: &[u8],
    plaintext: &[u8],
    mime: &str,
    filename: &str,
    nonce: [u8; NONCE_BYTES],
) -> Result<EncryptedMedia, MediaCipherError> {
    let key: [u8; 32] = key32.try_into().map_err(|_| MediaCipherError::InvalidKey)?;
    let plaintext_hash: [u8; 32] = Sha256::digest(plaintext).into();
    let associated = aad(mime, filename, &plaintext_hash);
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&key));
    let blob = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: plaintext,
                aad: &associated,
            },
        )
        .map_err(|_| MediaCipherError::AuthenticationFailed)?;
    Ok(EncryptedMedia {
        blob,
        nonce,
        plaintext_hash,
    })
}

pub fn decrypt(
    key32: &[u8],
    blob: &[u8],
    nonce: &[u8],
    mime: &str,
    filename: &str,
    expected_plaintext_hash: &[u8],
) -> Result<Vec<u8>, MediaCipherError> {
    let key: [u8; 32] = key32.try_into().map_err(|_| MediaCipherError::InvalidKey)?;
    let nonce_arr: [u8; NONCE_BYTES] = nonce
        .try_into()
        .map_err(|_| MediaCipherError::InvalidNonce)?;
    let hash_arr: [u8; 32] = expected_plaintext_hash
        .try_into()
        .map_err(|_| MediaCipherError::InvalidHash)?;
    let associated = aad(mime, filename, &hash_arr);
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&key));
    let plaintext = cipher
        .decrypt(
            Nonce::from_slice(&nonce_arr),
            Payload {
                msg: blob,
                aad: &associated,
            },
        )
        .map_err(|_| MediaCipherError::AuthenticationFailed)?;
    let actual_hash: [u8; 32] = Sha256::digest(&plaintext).into();
    if actual_hash != hash_arr {
        return Err(MediaCipherError::PlaintextHashMismatch);
    }
    Ok(plaintext)
}

pub fn decrypt_ref(
    key32: &[u8],
    blob: &[u8],
    media_ref: &MediaReference,
) -> Result<Vec<u8>, MediaCipherError> {
    if media_ref.version != MEDIA_VERSION {
        return Err(MediaCipherError::UnsupportedVersion(
            media_ref.version.clone(),
        ));
    }
    let nonce = hex::decode(&media_ref.nonce_hex)
        .ok()
        .filter(|b| b.len() == NONCE_BYTES)
        .ok_or(MediaCipherError::InvalidNonceHex)?;
    let hash = hex::decode(&media_ref.plaintext_hash_hex)
        .ok()
        .filter(|b| b.len() == 32)
        .ok_or(MediaCipherError::InvalidHashHex)?;
    decrypt(
        key32,
        blob,
        &nonce,
        &media_ref.mime,
        &media_ref.filename,
        &hash,
    )
}

/// Opens a blob piece by piece as it arrives, so a large file never has to
/// be held whole: the same cipher as [`decrypt`], ChaCha20 with Poly1305 as
/// RFC 8439 puts them together. What [`MediaOpener::update`] gives back is
/// not yet authenticated: it may be written only where nobody reads it
/// until [`MediaOpener::finish`] has checked the tag and the plaintext's
/// hash.
pub struct MediaOpener {
    cipher: ChaCha20,
    mac: Poly1305,
    /// Ciphertext not yet given to the MAC: less than one of its blocks.
    partial: [u8; MAC_BLOCK],
    partial_len: usize,
    /// The last [`TAG_BYTES`] seen, which are the tag if the blob ends here.
    held: [u8; TAG_BYTES],
    held_len: usize,
    aad_len: u64,
    ciphertext_len: u64,
    hasher: Sha256,
    expected_hash: [u8; 32],
}

const MAC_BLOCK: usize = 16;
/// The most ChaCha20 encrypts under one nonce, as `chacha20poly1305` has it.
const MOST_CIPHERTEXT: u64 = (u32::MAX as u64 - 1) * 64;

impl MediaOpener {
    pub fn new(key32: &[u8], media_ref: &MediaReference) -> Result<Self, MediaCipherError> {
        if media_ref.version != MEDIA_VERSION {
            return Err(MediaCipherError::UnsupportedVersion(
                media_ref.version.clone(),
            ));
        }
        let key: [u8; 32] = key32.try_into().map_err(|_| MediaCipherError::InvalidKey)?;
        let nonce: [u8; NONCE_BYTES] = hex::decode(&media_ref.nonce_hex)
            .ok()
            .and_then(|b| b.try_into().ok())
            .ok_or(MediaCipherError::InvalidNonceHex)?;
        let expected_hash: [u8; 32] = hex::decode(&media_ref.plaintext_hash_hex)
            .ok()
            .and_then(|b| b.try_into().ok())
            .ok_or(MediaCipherError::InvalidHashHex)?;
        let mut cipher = ChaCha20::new(&key.into(), &nonce.into());
        let mut mac_key = poly1305::Key::default();
        cipher.apply_keystream(&mut mac_key);
        let mut mac = Poly1305::new(&mac_key);
        mac_key.zeroize();
        // The message is encrypted from the second block on.
        cipher.seek(64u64);
        let associated = aad(&media_ref.mime, &media_ref.filename, &expected_hash);
        mac.update_padded(&associated);
        Ok(Self {
            cipher,
            mac,
            partial: [0; MAC_BLOCK],
            partial_len: 0,
            held: [0; TAG_BYTES],
            held_len: 0,
            aad_len: associated.len() as u64,
            ciphertext_len: 0,
            hasher: Sha256::new(),
            expected_hash,
        })
    }
}

impl MediaOpener {
    /// Takes the next piece of the blob and puts in `out`, in place of what
    /// it held, the plaintext of all of it so far but the last
    /// [`TAG_BYTES`], which may be the tag.
    pub fn update(&mut self, piece: &[u8], out: &mut Vec<u8>) -> Result<(), MediaCipherError> {
        out.clear();
        out.extend_from_slice(&self.held[..self.held_len]);
        out.extend_from_slice(piece);
        let keep = out.len().min(TAG_BYTES);
        let body = out.len() - keep;
        self.held[..keep].copy_from_slice(&out[body..]);
        self.held_len = keep;
        out.truncate(body);
        self.ciphertext_len += body as u64;
        if self.ciphertext_len > MOST_CIPHERTEXT {
            return Err(MediaCipherError::AuthenticationFailed);
        }
        self.authenticate(&out[..]);
        self.cipher.apply_keystream(out);
        self.hasher.update(&out[..]);
        Ok(())
    }

    fn authenticate(&mut self, mut ciphertext: &[u8]) {
        if self.partial_len > 0 {
            let take = (MAC_BLOCK - self.partial_len).min(ciphertext.len());
            self.partial[self.partial_len..self.partial_len + take]
                .copy_from_slice(&ciphertext[..take]);
            self.partial_len += take;
            ciphertext = &ciphertext[take..];
            if self.partial_len < MAC_BLOCK {
                return;
            }
            self.mac.update_padded(&self.partial);
            self.partial_len = 0;
        }
        let whole = ciphertext.len() / MAC_BLOCK * MAC_BLOCK;
        // Whole blocks only, so nothing is padded here.
        self.mac.update_padded(&ciphertext[..whole]);
        let rest = &ciphertext[whole..];
        self.partial[..rest.len()].copy_from_slice(rest);
        self.partial_len = rest.len();
    }

    /// Checks the tag, then the plaintext's hash: the blob was whole and
    /// unchanged only if both hold.
    pub fn finish(mut self) -> Result<(), MediaCipherError> {
        if self.held_len != TAG_BYTES {
            return Err(MediaCipherError::AuthenticationFailed);
        }
        if self.partial_len > 0 {
            let partial = self.partial;
            self.mac.update_padded(&partial[..self.partial_len]);
        }
        let mut lengths = poly1305::Block::default();
        lengths[..8].copy_from_slice(&self.aad_len.to_le_bytes());
        lengths[8..].copy_from_slice(&self.ciphertext_len.to_le_bytes());
        self.mac.update(&[lengths]);
        let tag = poly1305::Block::from(self.held);
        self.mac
            .verify(&tag)
            .map_err(|_| MediaCipherError::AuthenticationFailed)?;
        let actual: [u8; 32] = self.hasher.finalize().into();
        if actual != self.expected_hash {
            return Err(MediaCipherError::PlaintextHashMismatch);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sealed(len: usize) -> (Vec<u8>, Vec<u8>, MediaReference) {
        let key = vec![7u8; 32];
        let plain: Vec<u8> = (0..len).map(|i| (i * 31 % 251) as u8).collect();
        let enc = encrypt(&key, &plain, "video/mp4", "clip.mp4").unwrap();
        let media_ref = MediaReference {
            url: String::new(),
            mime: "video/mp4".into(),
            filename: "clip.mp4".into(),
            plaintext_hash_hex: enc.plaintext_hash_hex(),
            nonce_hex: enc.nonce_hex(),
            version: MEDIA_VERSION.into(),
            dim: None,
            blurhash: None,
            thumbhash: None,
            alt: None,
            duration_ms: None,
            waveform: None,
        };
        (plain, enc.blob, media_ref)
    }

    fn open_in_pieces(
        key: &[u8],
        blob: &[u8],
        media_ref: &MediaReference,
        piece: usize,
    ) -> Result<Vec<u8>, MediaCipherError> {
        let mut opener = MediaOpener::new(key, media_ref)?;
        let mut plain = Vec::new();
        let mut out = Vec::new();
        for chunk in blob.chunks(piece.max(1)) {
            opener.update(chunk, &mut out)?;
            plain.extend_from_slice(&out);
        }
        opener.finish()?;
        Ok(plain)
    }

    /// Opened piece by piece, in pieces of any size, a blob gives what the
    /// whole-blob cipher gives: across the MAC's 16-byte blocks, ChaCha20's
    /// 64-byte blocks and a tag split between pieces.
    #[test]
    fn a_blob_opened_in_pieces_is_the_file_it_sealed() {
        let key = [7u8; 32];
        for len in [0, 1, 15, 16, 17, 63, 64, 65, 1000, 70_001] {
            let (plain, blob, media_ref) = sealed(len);
            assert_eq!(decrypt_ref(&key, &blob, &media_ref).unwrap(), plain);
            for piece in [1, 3, 16, 17, 64, 4096, blob.len()] {
                let opened = open_in_pieces(&key, &blob, &media_ref, piece)
                    .unwrap_or_else(|e| panic!("{len} bytes in pieces of {piece}: {e}"));
                assert_eq!(opened, plain, "{len} bytes in pieces of {piece}");
            }
        }
    }

    /// Any changed byte, a cut blob, another key or another name is refused
    /// at the end, as the whole-blob cipher refuses it.
    #[test]
    fn a_changed_or_cut_blob_is_refused() {
        let key = [7u8; 32];
        let (_, blob, media_ref) = sealed(5000);
        for at in [
            0,
            63,
            64,
            2500,
            blob.len() - 17,
            blob.len() - 16,
            blob.len() - 1,
        ] {
            let mut changed = blob.clone();
            changed[at] ^= 1;
            assert!(
                matches!(
                    open_in_pieces(&key, &changed, &media_ref, 777),
                    Err(MediaCipherError::AuthenticationFailed)
                ),
                "byte {at}"
            );
        }
        for cut in [0, 10, 16, blob.len() - 1] {
            assert!(
                open_in_pieces(&key, &blob[..cut], &media_ref, 100).is_err(),
                "cut {cut}"
            );
        }
        assert!(open_in_pieces(&[8u8; 32], &blob, &media_ref, 100).is_err());
        let renamed = MediaReference {
            filename: "other.mp4".into(),
            ..media_ref.clone()
        };
        assert!(open_in_pieces(&key, &blob, &renamed, 100).is_err());
    }
}
