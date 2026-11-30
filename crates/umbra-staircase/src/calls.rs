//! End-to-end encrypted calls over Cordn (Hushwire + LiveKit) matching `staircase/docs/calls.md`,
//! `CallAnnouncement.kt`, `CallKeys.kt`, and `CallsRelayClient.kt`.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::{
    chat::kinds::KIND_CALL,
    codec::Envelope,
    nostr::{event::NostrEvent, relay::now_unix_secs, NostrKeys},
    store::MessageRecord,
};

type HmacSha256 = Hmac<Sha256>;

/// Default Hushwire token service URL (`CallSettings.DEFAULT_RELAY` in Staircase).
pub const DEFAULT_CALL_SERVICE: &str = "https://hushwire.exe.xyz";

/// Known public Hushwire token-service instances, used to seed the
/// user-configurable server list. Calls advertise their service in the
/// announcement, so any instance interoperates — this list only decides
/// which infrastructure the local user's *own* calls start on.
pub const DEFAULT_HUSHWIRE_SERVERS: &[&str] = &[
    "https://hushwire.exe.xyz",
    "https://hushwire.hivetalk.org",
    "https://hushwire-dev.exe.xyz",
];

/// NIP-98 HTTP Auth event kind.
pub const HTTP_AUTH_KIND: u16 = 27235;

/// LiveKit shared-key ring slots (`epoch mod 16`).
pub const KEY_RING_SLOTS: u64 = 16;

/// LiveKit frame cryptor ratchet window size (`0` per Staircase interop spec).
pub const RATCHET_WINDOW_SIZE: i32 = 0;

/// LiveKit frame cryptor failure tolerance (`-1` per Staircase interop spec).
pub const FAILURE_TOLERANCE: i32 = -1;

const FRAME_INFO: &[u8] = b"cordn-e2ee-call";
const AUTH_INFO_PREFIX: &str = "staircase-call-auth";
const TAG_ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
const CALL_ID_BYTES: usize = 32;
const IDENTITY_SECRET_BYTES: usize = 32;
const DEVICE_TAG_CHARS: usize = 8;
const MAX_CALL_TAGS: usize = 32;
const MAX_TITLE_BYTES: usize = 256;
const MAX_STRAND_BYTES: usize = 128;

/// secp256k1 curve order `n` (big-endian) for `reduce_to_scalar`.
const CURVE_ORDER: [u8; 32] = [
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
    0xFE, 0xBA, 0xAE, 0xDC, 0xE6, 0xAF, 0x48, 0xA0, 0x3B, 0xBF, 0xD2, 0x5E, 0x8C, 0xD0, 0x36,
    0x41, 0x41,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CallStatus {
    Live,
    Ended,
}

impl CallStatus {
    pub fn wire(self) -> &'static str {
        match self {
            Self::Live => "open",
            Self::Ended => "closed",
        }
    }

    pub fn from_wire(value: Option<&str>) -> Option<Self> {
        let v = value?.trim();
        if v.is_empty() {
            None
        } else if v == "open" {
            Some(Self::Live)
        } else {
            Some(Self::Ended)
        }
    }
}

/// NIP-53 `kind 30312` "interactive room" call announcement sealed inside a Cordn MLS group.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallAnnouncement {
    pub call_id: String,
    pub service: String,
    pub status: CallStatus,
    pub starts_at: i64,
    pub identity_secret: Option<String>,
    pub ends_at: Option<i64>,
    pub title: Option<String>,
    #[serde(default)]
    pub strand: Option<String>,
}

impl CallAnnouncement {
    pub fn new_open(service: Option<&str>, title: Option<String>, starts_at: i64) -> Self {
        let svc = service
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_CALL_SERVICE)
            .to_owned();
        Self {
            call_id: CallKeys::new_call_id(),
            service: svc,
            status: CallStatus::Live,
            starts_at,
            identity_secret: Some(CallKeys::new_identity_secret()),
            ends_at: None,
            title: title.filter(|t| !t.trim().is_empty() && t.len() <= MAX_TITLE_BYTES),
            strand: None,
        }
    }

    pub fn ended(&self, at: i64) -> Self {
        Self {
            call_id: self.call_id.clone(),
            service: self.service.clone(),
            status: CallStatus::Ended,
            starts_at: self.starts_at,
            identity_secret: None,
            ends_at: Some(at),
            title: self.title.clone(),
            strand: self.strand.clone(),
        }
    }

    pub fn tags(&self) -> Vec<Vec<String>> {
        let mut out = vec![
            vec!["d".to_owned(), self.call_id.clone()],
            vec!["service".to_owned(), self.service.clone()],
            vec!["status".to_owned(), self.status.wire().to_owned()],
        ];
        if self.status == CallStatus::Live
            && let Some(ref secret) = self.identity_secret
        {
            out.push(vec!["identity-secret".to_owned(), secret.clone()]);
        }
        out.push(vec!["starts".to_owned(), self.starts_at.to_string()]);
        if let Some(ends) = self.ends_at {
            out.push(vec!["ends".to_owned(), ends.to_string()]);
        }
        if let Some(ref title) = self.title {
            out.push(vec!["room".to_owned(), title.clone()]);
        }
        if let Some(ref strand) = self.strand {
            out.push(vec!["strand".to_owned(), strand.clone()]);
        }
        out.push(vec![
            "alt".to_owned(),
            if self.status == CallStatus::Ended {
                "Call ended".to_owned()
            } else {
                "Call started".to_owned()
            },
        ]);
        out
    }

    pub fn encode(&self, pubkey: &str, created_at: i64) -> Envelope {
        Envelope::build(pubkey, KIND_CALL as u16, self.tags(), "", created_at)
    }

    pub fn decode(kind: i32, tags: &[Vec<String>]) -> Option<Self> {
        if kind != KIND_CALL || tags.len() > MAX_CALL_TAGS {
            return None;
        }
        let first = |name: &str| -> Option<&str> {
            tags.iter()
                .find(|t| t.len() >= 2 && t[0] == name)
                .map(|t| t[1].as_str())
        };
        let call_id = first("d")?;
        if !CallKeys::is_call_id(call_id) {
            return None;
        }
        let service = first("service")?.trim();
        if service.is_empty() {
            return None;
        }
        let status = CallStatus::from_wire(first("status"))?;
        let starts_at: i64 = first("starts")?.parse().ok()?;
        let identity_secret = first("identity-secret")
            .filter(|s| CallKeys::is_identity_secret(s))
            .map(str::to_owned);
        if status == CallStatus::Live && identity_secret.is_none() {
            return None;
        }
        let ends_at = first("ends").and_then(|s| s.parse::<i64>().ok());
        let title = first("room")
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= MAX_TITLE_BYTES)
            .map(str::to_owned);
        let strand = first("strand")
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= MAX_STRAND_BYTES)
            .map(str::to_owned);
        Some(Self {
            call_id: call_id.to_owned(),
            service: service.to_owned(),
            status,
            starts_at,
            identity_secret,
            ends_at,
            title,
            strand,
        })
    }

    /// Finds the newest announcement for each `d` tag in timeline order and returns the newest
    /// `Live` call announcement (if any), plus all current call states by `call_id`.
    pub fn active_in_messages(
        messages: &[MessageRecord],
    ) -> (Option<CallAnnouncement>, HashMap<String, CallAnnouncement>) {
        let mut by_id: HashMap<String, CallAnnouncement> = HashMap::new();
        let mut order: Vec<String> = Vec::new();
        for m in messages {
            if let Some(ann) = Self::decode(m.kind, &m.tags) {
                if !by_id.contains_key(&ann.call_id) {
                    order.push(ann.call_id.clone());
                } else {
                    order.retain(|id| id != &ann.call_id);
                    order.push(ann.call_id.clone());
                }
                by_id.insert(ann.call_id.clone(), ann);
            }
        }
        let live = order
            .iter()
            .rev()
            .filter_map(|id| by_id.get(id))
            .find(|ann| ann.status == CallStatus::Live)
            .cloned();
        (live, by_id)
    }
}

/// Cryptographic key and pseudonym derivations for Cordn E2EE calls (`CallKeys.kt`).
pub struct CallKeys;

impl CallKeys {
    pub fn new_call_id() -> String {
        let mut bytes = [0u8; CALL_ID_BYTES];
        rand::rng().fill_bytes(&mut bytes);
        hex::encode(bytes)
    }

    pub fn is_call_id(value: &str) -> bool {
        value.len() == CALL_ID_BYTES * 2
            && value
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }

    pub fn new_identity_secret() -> String {
        let mut bytes = [0u8; IDENTITY_SECRET_BYTES];
        rand::rng().fill_bytes(&mut bytes);
        hex::encode(bytes)
    }

    pub fn is_identity_secret(value: &str) -> bool {
        value.len() == IDENTITY_SECRET_BYTES * 2
            && value
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }

    pub fn new_device_tag() -> String {
        let mut bytes = [0u8; DEVICE_TAG_CHARS];
        rand::rng().fill_bytes(&mut bytes);
        bytes
            .iter()
            .map(|&b| TAG_ALPHABET[(b as usize) % TAG_ALPHABET.len()] as char)
            .collect()
    }

    /// Derives the 64-character lowercase hex `frame_key` for LiveKit's PBKDF2 shared-key ring:
    /// `HKDF-SHA256(salt = call_id_bytes, ikm = exporter, info = "cordn-e2ee-call", L = 32)`.
    pub fn frame_key(exporter: &[u8; 32], call_id: &str) -> Option<String> {
        if !Self::is_call_id(call_id) {
            return None;
        }
        let salt = hex::decode(call_id).ok()?;
        let hk = Hkdf::<Sha256>::new(Some(&salt), exporter);
        let mut out = [0u8; 32];
        hk.expand(FRAME_INFO, &mut out).ok()?;
        Some(hex::encode(out))
    }

    /// Key slot index in LiveKit's 16-slot shared key ring (`epoch mod 16`).
    pub fn key_index(epoch: u64) -> i32 {
        (epoch % KEY_RING_SLOTS) as i32
    }

    /// Member's pseudonym in the call:
    /// `lowercase_hex(HMAC-SHA256(key = identity_secret_bytes, msg = lowercase(member_pubkey_hex)))`.
    pub fn pseudonym(identity_secret: &str, member_pubkey_hex: &str) -> Option<String> {
        if !Self::is_identity_secret(identity_secret) {
            return None;
        }
        let key = hex::decode(identity_secret).ok()?;
        let mut mac = HmacSha256::new_from_slice(&key).ok()?;
        mac.update(member_pubkey_hex.trim().to_ascii_lowercase().as_bytes());
        let bytes = mac.finalize().into_bytes();
        Some(hex::encode(bytes))
    }

    /// Full 73-character LiveKit participant identity (`"<pseudonym>:<device_tag>"`).
    pub fn identity(pseudonym: &str, device_tag: &str) -> String {
        format!("{pseudonym}:{device_tag}")
    }

    /// Extracts the 64-char pseudonym prefix before `:` from a LiveKit participant identity.
    pub fn pseudonym_of(identity: &str) -> &str {
        identity.split(':').next().unwrap_or(identity)
    }

    /// Builds a `pseudonym -> member_pubkey_hex` lookup map for all group member pubkeys.
    pub fn pseudonym_map(
        identity_secret: &str,
        member_pubkeys: &[String],
    ) -> HashMap<String, String> {
        let mut map = HashMap::with_capacity(member_pubkeys.len());
        for pk in member_pubkeys {
            let norm = pk.trim().to_ascii_lowercase();
            if let Some(p) = Self::pseudonym(identity_secret, &norm) {
                map.insert(p, norm);
            }
        }
        map
    }

    /// Derives the per-call throwaway Nostr keypair used to sign the NIP-98 Hushwire token request:
    /// `HKDF-Expand(prk = exporter, info = "staircase-call-auth" + call_id + lowercase(member_pk), L = 32) mod n`.
    pub fn ephemeral_keys(
        exporter: &[u8; 32],
        call_id: &str,
        member_pubkey_hex: &str,
    ) -> Option<NostrKeys> {
        let hk = Hkdf::<Sha256>::from_prk(exporter).ok()?;
        let info = format!(
            "{AUTH_INFO_PREFIX}{call_id}{}",
            member_pubkey_hex.trim().to_ascii_lowercase()
        );
        let mut seed = [0u8; 32];
        hk.expand(info.as_bytes(), &mut seed).ok()?;
        let scalar = reduce_to_scalar(seed);
        NostrKeys::from_secret_bytes(scalar).ok()
    }

    /// Formats a deterministic 30-digit E2EE voice privacy fingerprint (6 groups of 5 digits)
    /// bound to the current MLS `e2ee-call` exporter, `call_id`, and MLS epoch.
    pub fn privacy_code(exporter: &[u8; 32], call_id: &str, epoch: u64) -> String {
        let mut hasher = Sha256::new();
        hasher.update(b"umbra-e2ee-voice-sas-v1");
        hasher.update(exporter);
        hasher.update(call_id.as_bytes());
        hasher.update(epoch.to_be_bytes());
        let digest = hasher.finalize();
        let mut groups = Vec::with_capacity(6);
        for chunk in digest[..24].chunks_exact(4) {
            let val = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) % 100_000;
            groups.push(format!("{val:05}"));
        }
        groups.join(" ")
    }
}

fn reduce_to_scalar(bytes: [u8; 32]) -> [u8; 32] {
    let mut out = if bytes >= CURVE_ORDER {
        subtract_order(&bytes)
    } else {
        bytes
    };
    if out.iter().all(|&b| b == 0) {
        out[31] = 1;
    }
    out
}

fn subtract_order(value: &[u8; 32]) -> [u8; 32] {
    let mut out = [0u8; 32];
    let mut borrow: i32 = 0;
    for i in (0..32).rev() {
        let d = (value[i] as i32) - (CURVE_ORDER[i] as i32) - borrow;
        out[i] = (d & 0xFF) as u8;
        borrow = if d < 0 { 1 } else { 0 };
    }
    out
}

/// LiveKit access token and WebSocket URL returned by Hushwire (`POST {service}/api/get-token`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenGrant {
    pub token: String,
    pub url: String,
}

/// Requests a LiveKit join token from Hushwire (`POST {service}/api/get-token`) signed with
/// the throwaway NIP-98 (`kind 27235`) signer.
pub async fn request_hushwire_token(
    service_url: &str,
    room_name: &str,
    participant_name: &str,
    signer: &NostrKeys,
) -> Result<TokenGrant, String> {
    let endpoint = format!("{}/api/get-token", service_url.trim_end_matches('/'));
    let auth_event = NostrEvent::build_signed(
        signer,
        now_unix_secs(),
        HTTP_AUTH_KIND,
        vec![
            vec!["u".to_owned(), endpoint.clone()],
            vec!["method".to_owned(), "POST".to_owned()],
        ],
        "",
    )
    .map_err(|e| format!("Failed to sign NIP-98 call token request: {e}"))?;

    let signed_event_json = json!({
        "id": auth_event.id,
        "pubkey": auth_event.pubkey,
        "created_at": auth_event.created_at,
        "kind": auth_event.kind,
        "tags": auth_event.tags,
        "content": auth_event.content,
        "sig": auth_event.sig,
    })
    .to_string();

    let body = json!({
        "roomName": room_name,
        "participantName": participant_name,
        "pubkey": signer.public_key_hex(),
        "attributes": {
            "signed_event": signed_event_json,
        }
    });

    let started = Instant::now();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;

    let resp = client
        .post(&endpoint)
        .header("Content-Type", "application/json")
        .body(body.to_string())
        .send()
        .await
        .map_err(|e| {
            let elapsed_ms = started.elapsed().as_millis();
            tracing::warn!(service = service_url, elapsed_ms, error = %e, "Hushwire token request failed");
            format!("Call token service ({service_url}) is unreachable: {e}")
        })?;

    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    let elapsed_ms = started.elapsed().as_millis();
    match status {
        200 => {}
        402 => {
            tracing::warn!(service = service_url, status, elapsed_ms, "Hushwire token refused (subscription required)");
            return Err("Call relay requires a subscription (HTTP 402).".into());
        }
        403 => {
            tracing::warn!(service = service_url, status, elapsed_ms, "Hushwire token refused ephemeral registration");
            return Err("Call relay refused ephemeral room registration (HTTP 403).".into());
        }
        code => {
            tracing::warn!(service = service_url, status = code, elapsed_ms, "Hushwire token HTTP error");
            return Err(format!("Call relay returned HTTP {code}: {text}"));
        }
    }

    let parsed: serde_json::Value = serde_json::from_str(&text).map_err(|_| {
        tracing::warn!(service = service_url, elapsed_ms, "Hushwire token returned malformed JSON");
        "Call relay returned malformed JSON.".to_owned()
    })?;
    let token = parsed
        .get("token")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Call relay response missing `token`.".to_owned())?
        .to_owned();
    let url = parsed
        .get("url")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Call relay response missing `url`.".to_owned())?
        .to_owned();

    tracing::info!(service = service_url, sfu_url = %url, elapsed_ms, "received Hushwire call grant");
    Ok(TokenGrant { token, url })
}

/// Cumulative RTP receive counters for a remote audio track.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioCounters {
    pub participant: String,
    pub track: String,
    pub packets: u64,
    pub emitted: u64,
}

/// Cumulative RTP receive counters for a remote video track.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoCounters {
    pub participant: String,
    pub track: String,
    pub packets: u64,
    pub frames_decoded: u64,
}

#[derive(Clone, Copy, Debug)]
struct Streak {
    first: u64,
    last: u64,
}

/// Tracks which remote call participants cannot currently be decrypted (mirroring Staircase's
/// `DecryptWatch.kt`), requiring sustained failures over [`Self::DEFAULT_DWELL_MS`] before
/// surfacing an error so transient MLS commit re-keys never false-alarm.
#[derive(Clone, Debug)]
pub struct DecryptWatch {
    dwell_ms: u64,
    stale_ms: u64,
    streaks: HashMap<String, Streak>,
    last_audio: HashMap<String, AudioCounters>,
    last_video: HashMap<String, VideoCounters>,
}

impl Default for DecryptWatch {
    fn default() -> Self {
        Self::new(Self::DEFAULT_DWELL_MS, Self::DEFAULT_STALE_MS)
    }
}

impl DecryptWatch {
    pub const MIN_PACKETS: u64 = 10;
    pub const DEFAULT_DWELL_MS: u64 = 4_000;
    pub const DEFAULT_STALE_MS: u64 = 75_000;

    pub fn new(dwell_ms: u64, stale_ms: u64) -> Self {
        Self {
            dwell_ms,
            stale_ms,
            streaks: HashMap::new(),
            last_audio: HashMap::new(),
            last_video: HashMap::new(),
        }
    }

    pub fn failed(&mut self, participant: &str, now_ms: u64) {
        if let Some(streak) = self.streaks.get_mut(participant)
            && now_ms.saturating_sub(streak.last) <= self.stale_ms
        {
            streak.last = streak.last.max(now_ms);
            return;
        }
        self.streaks.insert(
            participant.to_owned(),
            Streak {
                first: now_ms,
                last: now_ms,
            },
        );
    }

    pub fn recovered(&mut self, participant: &str) {
        self.streaks.remove(participant);
    }

    pub fn retain(&mut self, present: &HashSet<String>) {
        self.streaks.retain(|k, _| present.contains(k));
    }

    pub fn clear(&mut self) {
        self.streaks.clear();
        self.last_audio.clear();
        self.last_video.clear();
    }

    pub fn audio_verdict(packets_delta: u64, emitted_delta: u64) -> Option<bool> {
        if emitted_delta > 0 {
            Some(false)
        } else if packets_delta >= Self::MIN_PACKETS {
            Some(true)
        } else {
            None
        }
    }

    pub fn video_verdict(packets_delta: u64, frames_decoded_delta: u64) -> Option<bool> {
        if frames_decoded_delta > 0 {
            Some(false)
        } else if packets_delta >= Self::MIN_PACKETS {
            Some(true)
        } else {
            None
        }
    }

    pub fn audio(&mut self, readings: &[AudioCounters], now_ms: u64) {
        let mut heard = HashSet::new();
        let mut deaf = HashSet::new();
        let mut active_tracks = HashSet::with_capacity(readings.len());
        for r in readings {
            active_tracks.insert(r.track.clone());
            let prev = self.last_audio.insert(r.track.clone(), r.clone());
            let Some(before) = prev else {
                continue;
            };
            match Self::audio_verdict(
                r.packets.saturating_sub(before.packets),
                r.emitted.saturating_sub(before.emitted),
            ) {
                Some(true) => {
                    deaf.insert(r.participant.clone());
                }
                Some(false) => {
                    heard.insert(r.participant.clone());
                }
                None => {}
            }
        }
        self.last_audio.retain(|k, _| active_tracks.contains(k));
        for p in &heard {
            self.recovered(p);
        }
        for p in deaf.difference(&heard) {
            self.failed(p, now_ms);
        }
    }

    pub fn video(&mut self, readings: &[VideoCounters], now_ms: u64) {
        let mut decoded = HashSet::new();
        let mut black = HashSet::new();
        let mut active_tracks = HashSet::with_capacity(readings.len());
        for r in readings {
            active_tracks.insert(r.track.clone());
            let prev = self.last_video.insert(r.track.clone(), r.clone());
            let Some(before) = prev else {
                continue;
            };
            match Self::video_verdict(
                r.packets.saturating_sub(before.packets),
                r.frames_decoded.saturating_sub(before.frames_decoded),
            ) {
                Some(true) => {
                    black.insert(r.participant.clone());
                }
                Some(false) => {
                    decoded.insert(r.participant.clone());
                }
                None => {}
            }
        }
        self.last_video.retain(|k, _| active_tracks.contains(k));
        for p in &decoded {
            self.recovered(p);
        }
        for p in black.difference(&decoded) {
            self.failed(p, now_ms);
        }
    }

    pub fn undecryptable(&mut self, now_ms: u64) -> HashSet<String> {
        self.streaks
            .retain(|_, streak| now_ms.saturating_sub(streak.last) <= self.stale_ms);
        self.streaks
            .iter()
            .filter(|(_, streak)| streak.last.saturating_sub(streak.first) >= self.dwell_ms)
            .map(|(k, _)| k.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn call_announcement_round_trips_and_keys_derive_deterministically() {
        let mut open = CallAnnouncement::new_open(
            Some(DEFAULT_CALL_SERVICE),
            Some("Builders Voice".into()),
            1763390000,
        );
        open.strand = Some("ab".repeat(32));
        let mut tags = open.tags();
        tags.push(vec!["x-future-tag".to_owned(), "tolerated".to_owned()]);
        let decoded = CallAnnouncement::decode(KIND_CALL, &tags).expect("valid open call");
        assert_eq!(decoded, open);

        let closed = open.ended(1763390642);
        let closed_decoded =
            CallAnnouncement::decode(KIND_CALL, &closed.tags()).expect("valid closed call");
        assert_eq!(closed_decoded.status, CallStatus::Ended);
        assert!(closed_decoded.identity_secret.is_none());
        assert_eq!(closed_decoded.ends_at, Some(1763390642));
        assert_eq!(closed_decoded.strand, open.strand);

        let exporter = [7u8; 32];
        let fk = CallKeys::frame_key(&exporter, &open.call_id).expect("frame key");
        assert_eq!(fk.len(), 64);
        assert_eq!(CallKeys::key_index(18), 2);

        let secret = open.identity_secret.as_deref().unwrap();
        let pk = "a".repeat(64);
        let pseudo = CallKeys::pseudonym(secret, &pk).expect("pseudonym");
        assert_eq!(pseudo.len(), 64);
        let tag = CallKeys::new_device_tag();
        let id = CallKeys::identity(&pseudo, &tag);
        assert_eq!(id.len(), 73);
        assert_eq!(CallKeys::pseudonym_of(&id), pseudo);

        let eph = CallKeys::ephemeral_keys(&exporter, &open.call_id, &pk).expect("ephemeral keys");
        assert_eq!(eph.public_key_hex().len(), 64);

        let sas = CallKeys::privacy_code(&exporter, &open.call_id, 18);
        assert_eq!(sas.len(), 35); // "XXXXX XXXXX XXXXX XXXXX XXXXX XXXXX"
        assert_eq!(sas.split(' ').count(), 6);
        assert_ne!(sas, CallKeys::privacy_code(&exporter, &open.call_id, 19));
    }

    #[test]
    fn staircase_v0144_call_keys_conformance_vectors() {
        let exporter: [u8; 32] = std::array::from_fn(|i| i as u8);
        let call_id = "11".repeat(32);
        let secret = "11".repeat(32);
        let alice = "aa".repeat(32);

        assert_eq!(
            CallKeys::frame_key(&exporter, &call_id).as_deref(),
            Some("b7f03da0468c3cf011fb964fe8192dd01a3db4cc60b2d3ae4a14ad06c90cef54"),
        );
        assert_eq!(
            CallKeys::pseudonym(&secret, &alice).as_deref(),
            Some("e5e4298b637a3ce1875bdbd27e72b64d884c2fb35fcf8a03a37c15a9a5439272"),
        );
        // Case-insensitive pubkey normalization must match Staircase.
        assert_eq!(
            CallKeys::pseudonym(&secret, &alice.to_ascii_uppercase()),
            CallKeys::pseudonym(&secret, &alice),
        );

        let eph = CallKeys::ephemeral_keys(&exporter, &call_id, &alice).expect("ephemeral keys");
        assert_eq!(
            eph.secret_hex(),
            "4cd2301782cca722ff96bba79e1e9955961350f98ec1ee7c7930123ee22ef7b4",
        );

        assert_eq!(CallKeys::key_index(0), 0);
        assert_eq!(CallKeys::key_index(4), 4);
        assert_eq!(CallKeys::key_index(15), 15);
        assert_eq!(CallKeys::key_index(16), 0);
        assert_eq!(CallKeys::key_index(31), 15);
        assert_eq!(CallKeys::key_index(16_003), 3);
        for epoch in 0u64..64 {
            assert_ne!(CallKeys::key_index(epoch), CallKeys::key_index(epoch + 1));
        }

        // Scalar reduction boundary vectors from CallKeysTest.kt.
        let one = format!("{}01", "00".repeat(31));
        assert_eq!(hex::encode(reduce_to_scalar(CURVE_ORDER)), one);
        let mut order_plus_one = CURVE_ORDER;
        order_plus_one[31] = order_plus_one[31].wrapping_add(1);
        assert_eq!(hex::encode(reduce_to_scalar(order_plus_one)), one);
        assert_eq!(
            hex::encode(reduce_to_scalar([0xFFu8; 32])),
            "000000000000000000000000000000014551231950b75fc4402da1732fc9bebe",
        );
        assert_eq!(hex::encode(reduce_to_scalar([0u8; 32])), one);
        let below = [0x7Fu8; 32];
        assert_eq!(reduce_to_scalar(below), below);
    }

    #[test]
    fn decrypt_watch_flags_sustained_failures_and_recovers_on_decoded_media() {
        let mut watch = DecryptWatch::default();
        watch.failed("alice:dev1", 1_000);
        assert!(watch.undecryptable(2_000).is_empty(), "single event below dwell");

        // Sustained video packets with zero decoded frames must flag after dwell_ms (4000ms).
        watch.video(
            &[VideoCounters {
                participant: "bob:dev1".to_owned(),
                track: "TR_V1".to_owned(),
                packets: 10,
                frames_decoded: 0,
            }],
            1_000,
        );
        watch.video(
            &[VideoCounters {
                participant: "bob:dev1".to_owned(),
                track: "TR_V1".to_owned(),
                packets: 30,
                frames_decoded: 0,
            }],
            3_000,
        );
        assert!(watch.undecryptable(3_000).is_empty());

        watch.video(
            &[VideoCounters {
                participant: "bob:dev1".to_owned(),
                track: "TR_V1".to_owned(),
                packets: 55,
                frames_decoded: 0,
            }],
            7_500,
        );
        assert!(watch.undecryptable(7_500).contains("bob:dev1"));

        // As soon as video frames decode, bob recovers immediately.
        watch.video(
            &[VideoCounters {
                participant: "bob:dev1".to_owned(),
                track: "TR_V1".to_owned(),
                packets: 70,
                frames_decoded: 5,
            }],
            9_000,
        );
        assert!(!watch.undecryptable(9_000).contains("bob:dev1"));

        // Audio counters: packets +50, emitted 0 -> failure -> sustained -> audio decodes -> recover.
        watch.audio(
            &[AudioCounters {
                participant: "carol:dev1".to_owned(),
                track: "TR_A1".to_owned(),
                packets: 100,
                emitted: 1_000,
            }],
            10_000,
        );
        watch.audio(
            &[AudioCounters {
                participant: "carol:dev1".to_owned(),
                track: "TR_A1".to_owned(),
                packets: 150,
                emitted: 1_000,
            }],
            11_000,
        );
        watch.audio(
            &[AudioCounters {
                participant: "carol:dev1".to_owned(),
                track: "TR_A1".to_owned(),
                packets: 200,
                emitted: 1_000,
            }],
            15_500,
        );
        assert!(watch.undecryptable(15_500).contains("carol:dev1"));

        // Retain drops departed peers; stale_ms expires quiet peers.
        watch.retain(&HashSet::new());
        assert!(watch.undecryptable(15_500).is_empty());

        watch.failed("dave:dev1", 20_000);
        watch.failed("dave:dev1", 25_000);
        assert!(watch.undecryptable(25_000).contains("dave:dev1"));
        assert!(watch.undecryptable(110_000).is_empty());
    }
}
