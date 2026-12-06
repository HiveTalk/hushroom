//! Pictures and videos out on the web that an event a message refers to
//! shows: fetched in the open, with nothing sent that says who asks.
//!
//! The address was chosen by whoever wrote the event, and the message's
//! sender chose the event, so it is held to rules before anything is sent:
//! `https`, a public host, the same of every redirect, and a size past which
//! the download is dropped. The request carries no cookie, no signature and
//! no name for this program.
//!
//! What this does not do: a public name that resolves to an address inside
//! the local network is still connected to.

use std::time::Duration;

use reqwest::{Client, redirect};

use crate::nostr::references::public_https;

/// The largest picture fetched.
pub const PICTURE_MOST: u64 = 20 * 1024 * 1024;
/// The largest video fetched. It is held in memory whole before it plays.
pub const VIDEO_MOST: u64 = 100 * 1024 * 1024;
const REDIRECTS: usize = 5;

#[derive(Clone)]
pub struct LinkedMediaClient {
    http: Client,
    allowed: fn(&str) -> bool,
}

impl LinkedMediaClient {
    pub fn new() -> Result<Self, String> {
        Self::allowing(public_https)
    }

    /// A client that fetches from, and follows redirects to, only the
    /// addresses `allowed` passes.
    fn allowing(allowed: fn(&str) -> bool) -> Result<Self, String> {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(120))
            .redirect(redirect::Policy::custom(move |attempt| {
                if attempt.previous().len() >= REDIRECTS {
                    attempt.error("too many redirects")
                } else if allowed(attempt.url().as_str()) {
                    attempt.follow()
                } else {
                    attempt.error("redirected to an address that is not fetched")
                }
            }))
            .build()
            .map_err(|error| format!("could not make the HTTP client: {error}"))?;
        Ok(Self { http, allowed })
    }

    /// The file at `address`, if it is at most `most` bytes.
    pub async fn fetch(&self, address: &str, most: u64) -> Result<Vec<u8>, String> {
        if !(self.allowed)(address) {
            return Err("that address is not fetched".into());
        }
        let mut answer = self
            .http
            .get(address)
            .send()
            .await
            .map_err(|error| format!("the download failed: {error}"))?;
        if !answer.status().is_success() {
            return Err(format!("the server answered {}", answer.status().as_u16()));
        }
        let too_large = || format!("the file is larger than {} MB", most / (1024 * 1024));
        if answer.content_length().is_some_and(|length| length > most) {
            return Err(too_large());
        }
        // The length a server states is its word; what arrives is counted.
        let mut bytes = Vec::new();
        while let Some(chunk) = answer
            .chunk()
            .await
            .map_err(|error| format!("the download broke off: {error}"))?
        {
            if (bytes.len() + chunk.len()) as u64 > most {
                return Err(too_large());
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A web server on this computer that answers each path as `answer`
    /// says: the head's lines after the status line, and the body.
    async fn server(answer: fn(&str, &str) -> (&'static str, String, Vec<u8>)) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let own = base.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let own = own.clone();
                tokio::spawn(async move {
                    let mut request = Vec::new();
                    let mut buffer = [0u8; 1024];
                    while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                        match stream.read(&mut buffer).await {
                            Ok(read) if read > 0 => request.extend_from_slice(&buffer[..read]),
                            _ => return,
                        }
                    }
                    let request = String::from_utf8_lossy(&request).into_owned();
                    let path = request.split_whitespace().nth(1).unwrap_or("/");
                    // What the request said of who asks, for the test below.
                    if path == "/echo" {
                        ASKED.lock().unwrap().push(request.to_ascii_lowercase());
                    }
                    let (status, head, body) = answer(&own, path);
                    let head = format!("HTTP/1.1 {status}\r\n{head}connection: close\r\n\r\n");
                    let _ = stream.write_all(head.as_bytes()).await;
                    let _ = stream.write_all(&body).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        base
    }

    static ASKED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

    fn pages(own: &str, path: &str) -> (&'static str, String, Vec<u8>) {
        let sized = |body: Vec<u8>| {
            (
                "200 OK",
                format!("content-length: {}\r\n", body.len()),
                body,
            )
        };
        match path {
            "/small" | "/echo" => sized(vec![7; 1000]),
            "/large" => sized(vec![7; 5000]),
            // Says nothing of its length, and sends more than is taken.
            "/endless" => ("200 OK", String::new(), vec![7; 5000]),
            "/moved" => ("302 Found", format!("location: {own}/small\r\n"), vec![]),
            "/moved-away" => (
                "302 Found",
                "location: http://elsewhere.test/x\r\n".into(),
                vec![],
            ),
            "/loop" => ("302 Found", format!("location: {own}/loop\r\n"), vec![]),
            _ => ("404 Not Found", "content-length: 0\r\n".into(), vec![]),
        }
    }

    fn on_this_computer(address: &str) -> bool {
        address.starts_with("http://127.0.0.1:")
    }

    #[tokio::test]
    async fn a_file_is_fetched_whole_or_not_at_all() {
        let base = server(pages).await;
        let client = LinkedMediaClient::allowing(on_this_computer).unwrap();
        let get = |path: &str| {
            let (client, address) = (client.clone(), format!("{base}{path}"));
            async move { client.fetch(&address, 2000).await }
        };
        assert_eq!(get("/small").await.unwrap(), vec![7; 1000]);
        // Too large by its own word, and too large whatever it says.
        assert!(get("/large").await.unwrap_err().contains("larger"));
        assert!(get("/endless").await.unwrap_err().contains("larger"));
        assert!(get("/missing").await.unwrap_err().contains("404"));

        // A redirect is followed to an address that would have been fetched,
        // and to no other, and not for ever.
        assert_eq!(get("/moved").await.unwrap(), vec![7; 1000]);
        assert!(get("/moved-away").await.is_err());
        assert!(get("/loop").await.is_err());
    }

    #[tokio::test]
    async fn the_request_says_nothing_of_who_asks() {
        let base = server(pages).await;
        let client = LinkedMediaClient::allowing(on_this_computer).unwrap();
        client.fetch(&format!("{base}/echo"), 2000).await.unwrap();
        let asked = ASKED.lock().unwrap().join("\n");
        assert!(asked.starts_with("get /echo "), "{asked}");
        for telling in [
            "cookie",
            "authorization",
            "user-agent",
            "referer",
            "hushroom",
        ] {
            assert!(!asked.contains(telling), "{telling} in {asked}");
        }
    }

    #[tokio::test]
    async fn only_https_at_a_public_host_is_fetched() {
        let base = server(pages).await;
        let client = LinkedMediaClient::new().unwrap();
        for address in [
            format!("{base}/small"),
            "https://127.0.0.1/a.png".into(),
            "https://localhost/a.png".into(),
            "https://nas.lan/a.png".into(),
            "file:///etc/hosts".into(),
            "ftp://files.example/a.png".into(),
        ] {
            let refused = client.fetch(&address, 2000).await.unwrap_err();
            assert_eq!(refused, "that address is not fetched", "{address}");
        }
    }
}
