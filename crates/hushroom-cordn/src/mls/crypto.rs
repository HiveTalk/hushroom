//! MLS Ciphersuite `0x0001` (`MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519`) cryptography
//! + RFC 9180 HPKE Base mode (`KEM 0x0020`, `KDF 0x0001`, `AEAD 0x0001`).

use crate::mls::tls::{TlsEncode, TlsError, TlsReader, TlsWriter};
use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes128Gcm, KeyInit, Nonce};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use rand::RngCore;
use sha2::{Digest, Sha256};
use thiserror::Error;
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret};

pub const CIPHERSUITE_ID: u16 = 0x0001;
pub const HASH_LEN: usize = 32;
pub const AEAD_KEY_LEN: usize = 16;
pub const AEAD_NONCE_LEN: usize = 12;
pub const KEM_SECRET_LEN: usize = 32;
pub const SIGNATURE_KEY_LEN: usize = 32;

const KEM_SUITE_ID: &[u8] = b"KEM\x00\x20";
const HPKE_SUITE_ID: &[u8] = b"HPKE\x00\x20\x00\x01\x00\x01";

pub const PKCS8_ED25519_PREFIX: [u8; 16] = [
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
];

#[derive(Debug, Error)]
pub enum MlsCryptoError {
    #[error("invalid key length or encoding: {0}")]
    InvalidKey(String),
    #[error("AEAD encryption/decryption failed")]
    AeadFailed,
    #[error("HKDF error")]
    HkdfError,
    #[error("TLS error: {0}")]
    Tls(#[from] TlsError),
}

pub fn random_bytes(len: usize) -> Vec<u8> {
    let mut out = vec![0u8; len];
    rand::rng().fill_bytes(&mut out);
    out
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let digest = Sha256::digest(data);
    let mut out = [0u8; 32];
    out.copy_from_slice(digest.as_slice());
    out
}

pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("HMAC handles any key size");
    mac.update(data);
    let mut out = [0u8; 32];
    out.copy_from_slice(mac.finalize().into_bytes().as_slice());
    out
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn hkdf_extract(salt: &[u8], ikm: &[u8]) -> Vec<u8> {
    let eff_salt = if salt.is_empty() {
        &[0u8; HASH_LEN][..]
    } else {
        salt
    };
    let (prk, _) = Hkdf::<Sha256>::extract(Some(eff_salt), ikm);
    prk.to_vec()
}

pub fn hkdf_expand(prk: &[u8], info: &[u8], length: usize) -> Result<Vec<u8>, MlsCryptoError> {
    if length > 255 * HASH_LEN {
        return Err(MlsCryptoError::HkdfError);
    }
    if length == 0 {
        return Ok(Vec::new());
    }
    let hk = Hkdf::<Sha256>::from_prk(prk).map_err(|_| MlsCryptoError::HkdfError)?;
    let mut okm = vec![0u8; length];
    hk.expand(info, &mut okm)
        .map_err(|_| MlsCryptoError::HkdfError)?;
    Ok(okm)
}

pub fn expand_with_label(
    secret: &[u8],
    label: &str,
    context: &[u8],
    length: usize,
) -> Result<Vec<u8>, MlsCryptoError> {
    expand_with_label_raw(secret, label.as_bytes(), context, length)
}

pub fn expand_with_label_raw(
    secret: &[u8],
    label: &[u8],
    context: &[u8],
    length: usize,
) -> Result<Vec<u8>, MlsCryptoError> {
    let mut full_label = Vec::with_capacity(8 + label.len());
    full_label.extend_from_slice(b"MLS 1.0 ");
    full_label.extend_from_slice(label);
    let mut w = TlsWriter::with_capacity(4 + full_label.len() + context.len());
    w.put_u16(length as u16);
    w.put_opaque_varint(&full_label);
    w.put_opaque_varint(context);
    hkdf_expand(secret, w.as_slice(), length)
}

pub fn derive_secret(secret: &[u8], label: &str) -> Result<Vec<u8>, MlsCryptoError> {
    expand_with_label(secret, label, &[], HASH_LEN)
}

pub fn derive_tree_secret(
    secret: &[u8],
    label: &str,
    generation: u32,
    length: usize,
) -> Result<Vec<u8>, MlsCryptoError> {
    expand_with_label(secret, label, &generation.to_be_bytes(), length)
}

pub fn ref_hash(label: &str, value: &[u8]) -> [u8; 32] {
    let mut w = TlsWriter::with_capacity(4 + label.len() + value.len());
    w.put_opaque_varint(label.as_bytes());
    w.put_opaque_varint(value);
    sha256(w.as_slice())
}

// --- AEAD (AES-128-GCM) ---

pub fn aead_encrypt(
    key: &[u8],
    nonce: &[u8],
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>, MlsCryptoError> {
    if key.len() != AEAD_KEY_LEN || nonce.len() != AEAD_NONCE_LEN {
        return Err(MlsCryptoError::InvalidKey(
            "AES-128-GCM key/nonce len".into(),
        ));
    }
    let cipher = Aes128Gcm::new_from_slice(key).map_err(|_| MlsCryptoError::AeadFailed)?;
    let n = Nonce::from_slice(nonce);
    cipher
        .encrypt(
            n,
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| MlsCryptoError::AeadFailed)
}

pub fn aead_decrypt(
    key: &[u8],
    nonce: &[u8],
    aad: &[u8],
    ciphertext: &[u8],
) -> Result<Vec<u8>, MlsCryptoError> {
    if key.len() != AEAD_KEY_LEN || nonce.len() != AEAD_NONCE_LEN {
        return Err(MlsCryptoError::InvalidKey(
            "AES-128-GCM key/nonce len".into(),
        ));
    }
    let cipher = Aes128Gcm::new_from_slice(key).map_err(|_| MlsCryptoError::AeadFailed)?;
    let n = Nonce::from_slice(nonce);
    cipher
        .decrypt(
            n,
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map_err(|_| MlsCryptoError::AeadFailed)
}

// --- Ed25519 ---

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ed25519KeyPair {
    /// 64 bytes: 32-byte seed || 32-byte public key (matching mls-quartz).
    pub private_key: Vec<u8>,
    pub public_key: Vec<u8>,
}

crate::mls::wipe::wipe_on_drop!(Ed25519KeyPair { private_key });

pub fn ed25519_seed_from_any(priv_bytes: &[u8]) -> Result<[u8; 32], MlsCryptoError> {
    match priv_bytes.len() {
        32 => Ok(priv_bytes.try_into().unwrap()),
        48 => {
            if priv_bytes[..16] != PKCS8_ED25519_PREFIX {
                return Err(MlsCryptoError::InvalidKey(
                    "unexpected PKCS#8 Ed25519 prefix".into(),
                ));
            }
            Ok(priv_bytes[16..48].try_into().unwrap())
        }
        64 => Ok(priv_bytes[..32].try_into().unwrap()),
        n => Err(MlsCryptoError::InvalidKey(format!(
            "unsupported Ed25519 private key length {n}"
        ))),
    }
}

pub fn ed25519_keypair_from_seed(seed: &[u8; 32]) -> Ed25519KeyPair {
    let sk = SigningKey::from_bytes(seed);
    let pk = sk.verifying_key().to_bytes();
    let mut priv64 = Vec::with_capacity(64);
    priv64.extend_from_slice(seed);
    priv64.extend_from_slice(&pk);
    Ed25519KeyPair {
        private_key: priv64,
        public_key: pk.to_vec(),
    }
}

pub fn ed25519_generate() -> Ed25519KeyPair {
    let mut seed = [0u8; 32];
    rand::rng().fill_bytes(&mut seed);
    ed25519_keypair_from_seed(&seed)
}

pub fn ed25519_public_from_private(priv_bytes: &[u8]) -> Result<Vec<u8>, MlsCryptoError> {
    let seed = ed25519_seed_from_any(priv_bytes)?;
    Ok(ed25519_keypair_from_seed(&seed).public_key.clone())
}

pub fn ed25519_pkcs8(priv_bytes: &[u8]) -> Result<Vec<u8>, MlsCryptoError> {
    let seed = ed25519_seed_from_any(priv_bytes)?;
    let mut out = Vec::with_capacity(48);
    out.extend_from_slice(&PKCS8_ED25519_PREFIX);
    out.extend_from_slice(&seed);
    Ok(out)
}

pub fn ed25519_sign(message: &[u8], priv_bytes: &[u8]) -> Result<Vec<u8>, MlsCryptoError> {
    let seed = ed25519_seed_from_any(priv_bytes)?;
    let sk = SigningKey::from_bytes(&seed);
    Ok(sk.sign(message).to_bytes().to_vec())
}

pub fn ed25519_verify(message: &[u8], sig_bytes: &[u8], pub_bytes: &[u8]) -> bool {
    let Ok(pk_arr): Result<[u8; 32], _> = pub_bytes.try_into() else {
        return false;
    };
    let Ok(sig_arr): Result<[u8; 64], _> = sig_bytes.try_into() else {
        return false;
    };
    let Ok(vk) = VerifyingKey::from_bytes(&pk_arr) else {
        return false;
    };
    let sig = Signature::from_bytes(&sig_arr);
    vk.verify(message, &sig).is_ok()
}

fn make_sign_content(label: &str, content: &[u8]) -> Vec<u8> {
    let mut full_label = Vec::with_capacity(8 + label.len());
    full_label.extend_from_slice(b"MLS 1.0 ");
    full_label.extend_from_slice(label.as_bytes());
    let mut w = TlsWriter::with_capacity(4 + full_label.len() + content.len());
    w.put_opaque_varint(&full_label);
    w.put_opaque_varint(content);
    w.into_bytes()
}

pub fn sign_with_label(
    signature_key: &[u8],
    label: &str,
    content: &[u8],
) -> Result<Vec<u8>, MlsCryptoError> {
    let sign_content = make_sign_content(label, content);
    ed25519_sign(&sign_content, signature_key)
}

pub fn verify_with_label(
    verification_key: &[u8],
    label: &str,
    content: &[u8],
    signature: &[u8],
) -> bool {
    let sign_content = make_sign_content(label, content);
    ed25519_verify(&sign_content, signature, verification_key)
}

// --- X25519 + RFC 9180 HPKE Base ---

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct X25519KeyPair {
    pub private_key: Vec<u8>,
    pub public_key: Vec<u8>,
}

crate::mls::wipe::wipe_on_drop!(X25519KeyPair { private_key });

pub fn x25519_generate() -> X25519KeyPair {
    let mut sk = [0u8; 32];
    rand::rng().fill_bytes(&mut sk);
    let pk = x25519_public_from_private(&sk).unwrap();
    X25519KeyPair {
        private_key: sk.to_vec(),
        public_key: pk,
    }
}

pub fn x25519_public_from_private(priv_bytes: &[u8]) -> Result<Vec<u8>, MlsCryptoError> {
    let sk_arr: [u8; 32] = priv_bytes
        .try_into()
        .map_err(|_| MlsCryptoError::InvalidKey("X25519 priv must be 32 bytes".into()))?;
    let secret = StaticSecret::from(sk_arr);
    let pk = X25519PublicKey::from(&secret);
    Ok(pk.as_bytes().to_vec())
}

pub fn x25519_dh(priv_bytes: &[u8], pub_bytes: &[u8]) -> Result<[u8; 32], MlsCryptoError> {
    let sk_arr: [u8; 32] = priv_bytes
        .try_into()
        .map_err(|_| MlsCryptoError::InvalidKey("X25519 priv must be 32 bytes".into()))?;
    let pk_arr: [u8; 32] = pub_bytes
        .try_into()
        .map_err(|_| MlsCryptoError::InvalidKey("X25519 pub must be 32 bytes".into()))?;
    let secret = StaticSecret::from(sk_arr);
    let peer = X25519PublicKey::from(pk_arr);
    Ok(secret.diffie_hellman(&peer).to_bytes())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HpkeCiphertext {
    pub kem_output: Vec<u8>,
    pub ciphertext: Vec<u8>,
}

impl TlsEncode for HpkeCiphertext {
    fn encode_tls(&self, w: &mut TlsWriter) {
        w.put_opaque_varint(&self.kem_output);
        w.put_opaque_varint(&self.ciphertext);
    }
}

impl HpkeCiphertext {
    pub fn decode_tls(r: &mut TlsReader<'_>) -> Result<Self, TlsError> {
        Ok(Self {
            kem_output: r.read_opaque_varint()?,
            ciphertext: r.read_opaque_varint()?,
        })
    }
}

fn hpke_labeled_extract(suite_id: &[u8], salt: &[u8], label: &[u8], ikm: &[u8]) -> Vec<u8> {
    let mut labeled_ikm = Vec::with_capacity(7 + suite_id.len() + label.len() + ikm.len());
    labeled_ikm.extend_from_slice(b"HPKE-v1");
    labeled_ikm.extend_from_slice(suite_id);
    labeled_ikm.extend_from_slice(label);
    labeled_ikm.extend_from_slice(ikm);
    hkdf_extract(salt, &labeled_ikm)
}

fn hpke_labeled_expand(
    suite_id: &[u8],
    prk: &[u8],
    label: &[u8],
    info: &[u8],
    length: usize,
) -> Result<Vec<u8>, MlsCryptoError> {
    let mut labeled_info = Vec::with_capacity(2 + 7 + suite_id.len() + label.len() + info.len());
    labeled_info.extend_from_slice(&(length as u16).to_be_bytes());
    labeled_info.extend_from_slice(b"HPKE-v1");
    labeled_info.extend_from_slice(suite_id);
    labeled_info.extend_from_slice(label);
    labeled_info.extend_from_slice(info);
    hkdf_expand(prk, &labeled_info, length)
}

fn kem_extract_and_expand(dh: &[u8], kem_context: &[u8]) -> Result<Vec<u8>, MlsCryptoError> {
    let eae_prk = zeroize::Zeroizing::new(hpke_labeled_extract(KEM_SUITE_ID, &[], b"eae_prk", dh));
    hpke_labeled_expand(
        KEM_SUITE_ID,
        &eae_prk,
        b"shared_secret",
        kem_context,
        KEM_SECRET_LEN,
    )
}

pub fn hpke_derive_key_pair(ikm: &[u8]) -> Result<X25519KeyPair, MlsCryptoError> {
    let dkp_prk = zeroize::Zeroizing::new(hpke_labeled_extract(KEM_SUITE_ID, &[], b"dkp_prk", ikm));
    let sk = hpke_labeled_expand(KEM_SUITE_ID, &dkp_prk, b"sk", &[], 32)?;
    let pk = x25519_public_from_private(&sk)?;
    Ok(X25519KeyPair {
        private_key: sk,
        public_key: pk,
    })
}

fn hpke_key_schedule_full(
    shared_secret: &[u8],
    info: &[u8],
) -> Result<[zeroize::Zeroizing<Vec<u8>>; 3], MlsCryptoError> {
    let psk_id_hash = hpke_labeled_extract(HPKE_SUITE_ID, &[], b"psk_id_hash", &[]);
    let info_hash = hpke_labeled_extract(HPKE_SUITE_ID, &[], b"info_hash", info);

    let mut ks_context = Vec::with_capacity(1 + psk_id_hash.len() + info_hash.len());
    ks_context.push(0x00); // Base mode
    ks_context.extend_from_slice(&psk_id_hash);
    ks_context.extend_from_slice(&info_hash);

    let secret = zeroize::Zeroizing::new(hpke_labeled_extract(
        HPKE_SUITE_ID,
        shared_secret,
        b"secret",
        &[],
    ));
    let key = hpke_labeled_expand(HPKE_SUITE_ID, &secret, b"key", &ks_context, AEAD_KEY_LEN)?;
    let base_nonce = hpke_labeled_expand(
        HPKE_SUITE_ID,
        &secret,
        b"base_nonce",
        &ks_context,
        AEAD_NONCE_LEN,
    )?;
    let exp_secret = hpke_labeled_expand(HPKE_SUITE_ID, &secret, b"exp", &ks_context, HASH_LEN)?;
    Ok([key, base_nonce, exp_secret].map(zeroize::Zeroizing::new))
}

pub fn hpke_seal_with_ephemeral(
    recipient_pub: &[u8],
    info: &[u8],
    aad: &[u8],
    plaintext: &[u8],
    ephemeral: &X25519KeyPair,
) -> Result<HpkeCiphertext, MlsCryptoError> {
    let dh = zeroize::Zeroizing::new(x25519_dh(&ephemeral.private_key, recipient_pub)?);
    let mut kem_ctx = Vec::with_capacity(64);
    kem_ctx.extend_from_slice(&ephemeral.public_key);
    kem_ctx.extend_from_slice(recipient_pub);
    let shared_secret = zeroize::Zeroizing::new(kem_extract_and_expand(&*dh, &kem_ctx)?);
    let [key, nonce, _] = hpke_key_schedule_full(&shared_secret, info)?;
    let ct = aead_encrypt(&key, &nonce, aad, plaintext)?;
    Ok(HpkeCiphertext {
        kem_output: ephemeral.public_key.clone(),
        ciphertext: ct,
    })
}

pub fn hpke_seal(
    recipient_pub: &[u8],
    info: &[u8],
    aad: &[u8],
    plaintext: &[u8],
) -> Result<HpkeCiphertext, MlsCryptoError> {
    let eph = x25519_generate();
    hpke_seal_with_ephemeral(recipient_pub, info, aad, plaintext, &eph)
}

pub fn hpke_open(
    recipient_priv: &[u8],
    enc: &[u8],
    info: &[u8],
    aad: &[u8],
    ciphertext: &[u8],
) -> Result<Vec<u8>, MlsCryptoError> {
    let dh = zeroize::Zeroizing::new(x25519_dh(recipient_priv, enc)?);
    let recipient_pub = x25519_public_from_private(recipient_priv)?;
    let mut kem_ctx = Vec::with_capacity(64);
    kem_ctx.extend_from_slice(enc);
    kem_ctx.extend_from_slice(&recipient_pub);
    let shared_secret = zeroize::Zeroizing::new(kem_extract_and_expand(&*dh, &kem_ctx)?);
    let [key, nonce, _] = hpke_key_schedule_full(&shared_secret, info)?;
    aead_decrypt(&key, &nonce, aad, ciphertext)
}

pub fn hpke_setup_base_r_export(
    enc: &[u8],
    recipient_priv: &[u8],
    info: &[u8],
    exporter_context: &[u8],
    length: usize,
) -> Result<Vec<u8>, MlsCryptoError> {
    let dh = zeroize::Zeroizing::new(x25519_dh(recipient_priv, enc)?);
    let recipient_pub = x25519_public_from_private(recipient_priv)?;
    let mut kem_ctx = Vec::with_capacity(64);
    kem_ctx.extend_from_slice(enc);
    kem_ctx.extend_from_slice(&recipient_pub);
    let shared_secret = zeroize::Zeroizing::new(kem_extract_and_expand(&*dh, &kem_ctx)?);
    let [_, _, exporter_secret] = hpke_key_schedule_full(&shared_secret, info)?;
    let ctx_hash = sha256(exporter_context);
    hpke_labeled_expand(HPKE_SUITE_ID, &exporter_secret, b"sec", &ctx_hash, length)
}

pub fn encrypt_with_label(
    public_key: &[u8],
    label: &str,
    context: &[u8],
    plaintext: &[u8],
) -> Result<HpkeCiphertext, MlsCryptoError> {
    let mut full_label = Vec::with_capacity(8 + label.len());
    full_label.extend_from_slice(b"MLS 1.0 ");
    full_label.extend_from_slice(label.as_bytes());
    let mut info = TlsWriter::default();
    info.put_opaque_varint(&full_label);
    info.put_opaque_varint(context);
    hpke_seal(public_key, info.as_slice(), &[], plaintext)
}

pub fn decrypt_with_label(
    private_key: &[u8],
    label: &str,
    context: &[u8],
    kem_output: &[u8],
    ciphertext: &[u8],
) -> Result<Vec<u8>, MlsCryptoError> {
    let mut full_label = Vec::with_capacity(8 + label.len());
    full_label.extend_from_slice(b"MLS 1.0 ");
    full_label.extend_from_slice(label.as_bytes());
    let mut info = TlsWriter::default();
    info.put_opaque_varint(&full_label);
    info.put_opaque_varint(context);
    hpke_open(private_key, kem_output, info.as_slice(), &[], ciphertext)
}
