//! Minimal Blossom client (BUD-01/02/06/11/12) compatible with `BlossomClient.kt` and `cordn-web`.

use crate::nostr::NostrKeys;
use crate::nostr::event::NostrEvent;
use crate::nostr::signer::AccountSigner;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use reqwest::Client;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use thiserror::Error;
use url::Url;

pub const AUTH_TTL_SECS: i64 = 5 * 60;
pub const PREFLIGHT_TIMEOUT: Duration = Duration::from_secs(10);
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
/// How long a delete may take.
const DELETE_TIMEOUT: Duration = Duration::from_secs(15);
/// No chunk of a fetch's body may take longer than this once the head is in.
const FETCH_STALL: Duration = Duration::from_secs(60);

#[derive(Debug, Error)]
pub enum BlossomError {
    #[error("{message}")]
    Failed {
        message: String,
        status: Option<u16>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadedBlob {
    pub url: String,
    pub sha256_hex: String,
    pub size: usize,
}

#[derive(Clone)]
pub struct BlossomClient {
    http: Client,
}

impl BlossomClient {
    pub fn new() -> Result<Self, BlossomError> {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(|e| BlossomError::Failed {
                message: format!("Failed to construct HTTP client: {e}"),
                status: None,
            })?;
        Ok(Self { http })
    }

    /// The largest byte limit any server advertised in a failure message,
    /// when one phrased its rejection as "exceed the N-byte limit" the way
    /// cordn's Blossom server does. Best effort: servers that stay silent
    /// about their limit simply contribute nothing.
    pub fn advertised_size_limit(message: &str) -> Option<u64> {
        let mut best = None;
        let bytes = message.as_bytes();
        for (idx, window) in bytes.windows(b"-byte limit".len()).enumerate() {
            if window != b"-byte limit" {
                continue;
            }
            let mut start = idx;
            while start > 0 && bytes[start - 1].is_ascii_digit() {
                start -= 1;
            }
            if start < idx
                && let Ok(text) = std::str::from_utf8(&bytes[start..idx])
                && let Ok(limit) = text.parse::<u64>()
            {
                best = Some(best.map_or(limit, |known: u64| known.max(limit)));
            }
        }
        best
    }

    pub fn host_of(server_url: &str) -> String {
        Url::parse(server_url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_else(|| server_url.to_string())
    }

    pub fn auth_event(
        keys: &NostrKeys,
        action: &str,
        server_url: &str,
        sha256_hex: Option<&str>,
        content: &str,
    ) -> Result<NostrEvent, BlossomError> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let mut tags = vec![
            vec!["t".to_string(), action.to_string()],
            vec!["expiration".to_string(), (now + AUTH_TTL_SECS).to_string()],
            vec!["server".to_string(), Self::host_of(server_url)],
        ];
        if let Some(x) = sha256_hex {
            tags.push(vec!["x".to_string(), x.to_string()]);
        }
        NostrEvent::build_signed(keys, now, 24242, tags, content).map_err(|e| {
            BlossomError::Failed {
                message: format!("Failed to sign Blossom auth event: {e}"),
                status: None,
            }
        })
    }

    /// Auth event signed by the account's signer, which may be a remote
    /// (NIP-46) signer, so uploads authenticate as the user rather than a
    /// throwaway key. Servers use that identity for member upload quotas.
    pub async fn auth_event_for(
        signer: &AccountSigner,
        action: &str,
        server_url: &str,
        sha256_hex: Option<&str>,
        content: &str,
    ) -> Result<NostrEvent, BlossomError> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let mut tags = vec![
            vec!["t".to_string(), action.to_string()],
            vec!["expiration".to_string(), (now + AUTH_TTL_SECS).to_string()],
            vec!["server".to_string(), Self::host_of(server_url)],
        ];
        if let Some(x) = sha256_hex {
            tags.push(vec!["x".to_string(), x.to_string()]);
        }
        signer
            .sign_event(now, 24242, tags, content.to_string())
            .await
            .map_err(|e| BlossomError::Failed {
                message: format!("Failed to sign Blossom auth event: {e}"),
                status: None,
            })
    }

    pub fn auth_header(event: &NostrEvent) -> String {
        let json = serde_json::to_string(event).unwrap_or_default();
        format!("Nostr {}", B64.encode(json.as_bytes()))
    }

    pub async fn upload(
        &self,
        server_url: &str,
        blob: &[u8],
        signer: Option<&AccountSigner>,
    ) -> Result<UploadedBlob, BlossomError> {
        let server = server_url.trim_end_matches('/');
        let hash = hex::encode(Sha256::digest(blob));
        let auth = match signer {
            Some(s) => {
                Self::auth_event_for(s, "upload", server, Some(&hash), "Upload encrypted media")
                    .await?
            }
            None => {
                let keys = NostrKeys::generate();
                Self::auth_event(
                    &keys,
                    "upload",
                    server,
                    Some(&hash),
                    "Upload encrypted media",
                )?
            }
        };
        self.upload_with_auth(server, blob, &hash, &auth).await
    }

    /// Uploads with the request signed by `keys`: for what must not be
    /// tied to the account, such as multi-device documents, which are
    /// signed by the tip's throwaway key (Cordn multi-device 12).
    pub async fn upload_signed_by(
        &self,
        server_url: &str,
        blob: &[u8],
        keys: &NostrKeys,
    ) -> Result<UploadedBlob, BlossomError> {
        let server = server_url.trim_end_matches('/');
        let hash = hex::encode(Sha256::digest(blob));
        let auth = Self::auth_event(keys, "upload", server, Some(&hash), "Upload a document")?;
        self.upload_with_auth(server, blob, &hash, &auth).await
    }

    /// Deletes a blob (BUD-02), the request signed by `keys`, which has to
    /// be the key that uploaded it. A blob the server no longer has counts
    /// as deleted.
    pub async fn delete_signed_by(
        &self,
        server_url: &str,
        sha256_hex: &str,
        keys: &NostrKeys,
    ) -> Result<(), BlossomError> {
        let server = server_url.trim_end_matches('/');
        let auth = Self::auth_event(
            keys,
            "delete",
            server,
            Some(sha256_hex),
            "Delete a document",
        )?;
        let res = self
            .http
            .delete(format!("{server}/{sha256_hex}"))
            .header(AUTHORIZATION, Self::auth_header(&auth))
            // Short: deletes run with the periodic sync, and one that
            // fails is tried at the next.
            .timeout(DELETE_TIMEOUT)
            .send()
            .await
            .map_err(|e| BlossomError::Failed {
                message: format!("Blossom delete on {server} failed: {e}"),
                status: None,
            })?;
        let status = res.status().as_u16();
        if (200..300).contains(&status) || status == 404 {
            Ok(())
        } else {
            Err(BlossomError::Failed {
                message: format!("Blossom delete on {server} failed ({status})"),
                status: Some(status),
            })
        }
    }

    async fn upload_with_auth(
        &self,
        server: &str,
        blob: &[u8],
        hash: &str,
        auth: &NostrEvent,
    ) -> Result<UploadedBlob, BlossomError> {
        let hash = hash.to_string();
        let auth_hdr = Self::auth_header(auth);

        // BUD-06 preflight check: honor explicit 413 rejections before sending body.
        let head_res = self
            .http
            .head(format!("{server}/upload"))
            .header("X-SHA-256", &hash)
            .header("X-Content-Length", blob.len().to_string())
            .header("X-Content-Type", "application/octet-stream")
            .header(AUTHORIZATION, &auth_hdr)
            .timeout(PREFLIGHT_TIMEOUT)
            .send()
            .await;
        if let Ok(resp) = head_res
            && resp.status().as_u16() == 413
        {
            let reason = resp
                .headers()
                .get("X-Reason")
                .and_then(|v| v.to_str().ok())
                .filter(|s| !s.trim().is_empty())
                .map(|s| format!(": {s}"))
                .unwrap_or_default();
            return Err(BlossomError::Failed {
                message: format!(
                    "{} will not take a file this big{reason}",
                    Self::host_of(server)
                ),
                status: Some(413),
            });
        }

        let res = self
            .http
            .put(format!("{server}/upload"))
            .header("X-SHA-256", &hash)
            .header(AUTHORIZATION, &auth_hdr)
            .header(CONTENT_TYPE, "application/octet-stream")
            .body(blob.to_vec())
            .send()
            .await
            .map_err(|e| BlossomError::Failed {
                message: format!("Could not reach {server}: {e}"),
                status: None,
            })?;
        let status = res.status().as_u16();
        if !(200..300).contains(&status) {
            let reason = res
                .headers()
                .get("X-Reason")
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(String::new);
            let body_hint = if reason.is_empty() {
                res.text()
                    .await
                    .unwrap_or_default()
                    .trim()
                    .chars()
                    .take(160)
                    .collect()
            } else {
                reason
            };
            let suffix = if body_hint.is_empty() {
                String::new()
            } else {
                format!(": {body_hint}")
            };
            let message = if status == 413 {
                format!(
                    "{} will not take a file this big{suffix}",
                    Self::host_of(server)
                )
            } else {
                format!("Blossom upload to {server} failed ({status}){suffix}")
            };
            return Err(BlossomError::Failed {
                message,
                status: Some(status),
            });
        }

        let body_text = res.text().await.map_err(|e| BlossomError::Failed {
            message: format!("Blossom descriptor read failed: {e}"),
            status: Some(status),
        })?;
        let descriptor: Value =
            serde_json::from_str(&body_text).map_err(|_| BlossomError::Failed {
                message: "Blossom upload returned a non-JSON descriptor".into(),
                status: Some(status),
            })?;
        let url = descriptor
            .get("url")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| BlossomError::Failed {
                message: "Blossom upload returned an unexpected descriptor".into(),
                status: Some(status),
            })?
            .to_string();
        if descriptor.get("sha256").and_then(Value::as_str) != Some(hash.as_str()) {
            return Err(BlossomError::Failed {
                message: "Blossom upload returned an unexpected descriptor (sha256 mismatch)"
                    .into(),
                status: Some(status),
            });
        }
        Ok(UploadedBlob {
            url,
            sha256_hex: hash,
            size: blob.len(),
        })
    }

    pub async fn fetch(&self, url: &str) -> Result<Vec<u8>, BlossomError> {
        let mut res = self.open(url, REQUEST_TIMEOUT).await?;
        let status = res.status().as_u16();
        tracing::debug!(%url, %status, "blossom head in");
        let mut bytes = Vec::new();
        loop {
            // The head's clock has run out once the body starts: a chunk that
            // never comes would hold the fetch open for good without a stall
            // bound of its own.
            let piece = tokio::time::timeout(FETCH_STALL, res.chunk())
                .await
                .map_err(|_| BlossomError::Failed {
                    message: "Blossom fetch stalled mid-body".into(),
                    status: Some(status),
                })?
                .map_err(|e| BlossomError::Failed {
                    message: format!("Blossom fetch body failed: {e}"),
                    status: Some(status),
                })?;
            let Some(piece) = piece else {
                break;
            };
            bytes.extend_from_slice(&piece);
        }
        Ok(bytes)
    }

    /// Whether a server answers `HEAD` for `url`, as `(status, content
    /// length)`: a presence probe that never asks for the body (BUD-01).
    /// Network errors come back as `Err`; a server that answers any status
    /// at all is `Ok`, so callers see `404` rather than a refused probe.
    pub async fn head(&self, url: &str) -> Result<(u16, Option<u64>), BlossomError> {
        let res = self
            .http
            .head(url)
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await
            .map_err(|e| BlossomError::Failed {
                message: format!("Blossom head failed: {e}"),
                status: None,
            })?;
        Ok((res.status().as_u16(), res.content_length()))
    }

    /// A blob's response, its status checked, to read piece by piece with
    /// [`reqwest::Response::chunk`]. `within` bounds the whole of it, the
    /// body read included.
    pub async fn open(
        &self,
        url: &str,
        within: Duration,
    ) -> Result<reqwest::Response, BlossomError> {
        let res = self
            .http
            .get(url)
            .timeout(within)
            .send()
            .await
            .map_err(|e| BlossomError::Failed {
                message: format!("Blossom fetch failed: {e}"),
                status: None,
            })?;
        let status = res.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(BlossomError::Failed {
                message: format!("Blossom fetch failed: {status}"),
                status: Some(status),
            });
        }
        Ok(res)
    }

    pub async fn verify_roundtrip(
        &self,
        url: &str,
        expected_sha256_hex: &str,
    ) -> Result<(), BlossomError> {
        let bytes = self.fetch(url).await?;
        let actual = hex::encode(Sha256::digest(&bytes));
        if !actual.eq_ignore_ascii_case(expected_sha256_hex) {
            return Err(BlossomError::Failed {
                message: "server served bytes that do not match the uploaded blob (round-trip sha256 mismatch)".into(),
                status: None,
            });
        }
        Ok(())
    }

    pub async fn upload_with_fallback(
        &self,
        servers: &[String],
        blob: &[u8],
        signer: Option<&AccountSigner>,
        verify: bool,
    ) -> Result<UploadedBlob, BlossomError> {
        if servers.is_empty() {
            return Err(BlossomError::Failed {
                message: "no Blossom servers configured".into(),
                status: None,
            });
        }
        let mut errors = Vec::new();
        for server in servers {
            match self.upload(server, blob, signer).await {
                Ok(up) => {
                    if verify && let Err(e) = self.verify_roundtrip(&up.url, &up.sha256_hex).await {
                        errors.push(format!("{}: {e}", Self::host_of(server)));
                        continue;
                    }
                    return Ok(up);
                }
                Err(e) => {
                    errors.push(format!("{}: {e}", Self::host_of(server)));
                }
            }
        }
        Err(BlossomError::Failed {
            message: errors.join("; "),
            status: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::BlossomClient;

    #[test]
    fn reads_the_byte_limit_servers_advertise() {
        let detail = "cordn.feeds.relay.tools: cordn.feeds.relay.tools will not take a file this big: blob would exceed the 8388608-byte limit; newlay.relay.tools: Could not reach server";
        assert_eq!(
            BlossomClient::advertised_size_limit(detail),
            Some(8_388_608)
        );
    }

    #[test]
    fn keeps_the_largest_limit_when_several_servers_answer() {
        let detail = "a: blob would exceed the 8388608-byte limit; b: blob would exceed the 52428800-byte limit";
        assert_eq!(
            BlossomClient::advertised_size_limit(detail),
            Some(52_428_800)
        );
    }

    #[test]
    fn says_nothing_when_servers_stay_silent_about_limits() {
        assert_eq!(
            BlossomClient::advertised_size_limit("upload failed (500)"),
            None
        );
    }
}
