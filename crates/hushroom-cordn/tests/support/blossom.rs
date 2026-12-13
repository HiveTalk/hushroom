//! A Blossom server small enough to read, for tests that send media.
//!
//! It keeps each blob in memory under the SHA-256 of its bytes, takes one by
//! `PUT /upload` and gives it back by `GET /<sha256>`. It checks no
//! authorization for those: it is where blobs are kept, not the thing under
//! test. `DELETE /<sha256>` (BUD-02) removes one only when the request is
//! signed by the key that uploaded it, as servers do.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Starts the server on a free local port and gives its `http://` address. It
/// runs until the test's runtime ends.
#[allow(dead_code)]
pub async fn start() -> String {
    start_recording().await.0
}

/// The same, with the public key that signed each upload's authorization,
/// in the order they came.
#[allow(dead_code)]
pub async fn start_recording() -> (String, Arc<Mutex<Vec<String>>>) {
    let signers: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let signers_out = signers.clone();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let store: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::new(Mutex::new(HashMap::new()));
    let uploaders: Arc<Mutex<HashMap<String, String>>> = Arc::new(Mutex::new(HashMap::new()));
    let base_url = format!("http://127.0.0.1:{port}");
    let base_clone = base_url.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let store = store.clone();
            let uploaders = uploaders.clone();
            let signers = signers.clone();
            let base = base_clone.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let mut header_end = None;
                let mut content_len = 0usize;
                loop {
                    let Ok(n) = socket.read(&mut tmp).await else {
                        return;
                    };
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if header_end.is_none()
                        && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                    {
                        header_end = Some(pos + 4);
                        let hdrs = String::from_utf8_lossy(&buf[..pos]);
                        for line in hdrs.lines() {
                            if let Some((k, v)) = line.split_once(':')
                                && k.trim().eq_ignore_ascii_case("content-length")
                            {
                                content_len = v.trim().parse().unwrap_or(0);
                            }
                        }
                    }
                    if let Some(end) = header_end
                        && buf.len() >= end + content_len
                    {
                        break;
                    }
                }
                let Some(end) = header_end else {
                    return;
                };
                let head = String::from_utf8_lossy(&buf[..end]).to_string();
                let body = &buf[end..buf.len().min(end + content_len)];
                let first_line = head.lines().next().unwrap_or("");
                let mut parts = first_line.split_whitespace();
                let method = parts.next().unwrap_or("");
                let path = parts.next().unwrap_or("/");
                if method == "HEAD" && path == "/upload" {
                    let _ = socket
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        )
                        .await;
                } else if method == "PUT" && path == "/upload" {
                    let sha = hex::encode(Sha256::digest(body));
                    if let Some(pubkey) = auth_pubkey(&head) {
                        signers.lock().unwrap().push(pubkey.clone());
                        uploaders.lock().unwrap().insert(sha.clone(), pubkey);
                    }
                    store.lock().unwrap().insert(sha.clone(), body.to_vec());
                    let resp_body = format!(
                        "{{\"url\":\"{base}/{sha}\",\"sha256\":\"{sha}\",\"size\":{}}}",
                        body.len()
                    );
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        resp_body.len(),
                        resp_body
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                } else if method == "DELETE" {
                    let key = path.trim_start_matches('/').to_string();
                    let owner = uploaders.lock().unwrap().get(&key).cloned();
                    let status = match owner {
                        None => "404 Not Found",
                        Some(owner) if auth_pubkey(&head).as_deref() == Some(owner.as_str()) => {
                            store.lock().unwrap().remove(&key);
                            uploaders.lock().unwrap().remove(&key);
                            "200 OK"
                        }
                        Some(_) => "401 Unauthorized",
                    };
                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                } else if method == "GET" {
                    let key = path.trim_start_matches('/').split('.').next().unwrap_or("");
                    let found = { store.lock().unwrap().get(key).cloned() };
                    if let Some(data) = found {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            data.len()
                        );
                        let _ = socket.write_all(hdr.as_bytes()).await;
                        let _ = socket.write_all(&data).await;
                    } else {
                        let _ = socket
                            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                    }
                }
            });
        }
    });
    (base_url, signers_out)
}

/// Who signed a request's `Authorization: Nostr <base64 event>`.
fn auth_pubkey(head: &str) -> Option<String> {
    use base64::Engine as _;
    let value = head.lines().find_map(|line| {
        let (k, v) = line.split_once(':')?;
        k.trim()
            .eq_ignore_ascii_case("authorization")
            .then(|| v.trim().to_string())
    })?;
    let encoded = value.strip_prefix("Nostr ")?;
    let json = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()?;
    let event: serde_json::Value = serde_json::from_slice(&json).ok()?;
    event["pubkey"].as_str().map(str::to_string)
}
