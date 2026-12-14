//! Whether a real media server takes a multi-device document's delete
//! (Cordn multi-device 12): one sealed document is uploaded signed by a
//! fresh throwaway key, as the tip's is, deleted with a request signed by
//! the same key, and fetched again.
//!
//! It does nothing unless `HUSHROOM_REAL_MEDIA_SERVER` names the server, so
//! that nothing reaches a real server unasked. It touches only the one blob
//! it uploads, and stores nothing. It runs with this crate built alone
//! (`cargo test -p hushroom-cordn --test real_media_server`), whose HTTP
//! client brings its own root certificates, as the app's has.

use std::time::{SystemTime, UNIX_EPOCH};

use hushroom_cordn::blossom::BlossomClient;
use hushroom_cordn::md::{DekSeal, Document, MetaDocument, document_address};
use hushroom_cordn::nostr::NostrKeys;

/// Built alone, this crate's HTTP client trusts the same certificate
/// authorities as the app's, so it reaches a real server; it only reads the
/// server's front page.
#[tokio::test]
async fn the_crate_alone_reaches_a_real_server_over_tls() {
    let Ok(server) = std::env::var("HUSHROOM_REAL_MEDIA_SERVER") else {
        eprintln!("HUSHROOM_REAL_MEDIA_SERVER not set: skipped");
        return;
    };
    // Installs the crate's TLS provider, as the app does.
    BlossomClient::new().unwrap();
    if let Err(e) = reqwest::Client::new().get(&server).send().await {
        let mut chain = format!("{e}");
        let mut src = std::error::Error::source(&e);
        while let Some(s) = src {
            chain.push_str(&format!(" <- {s}"));
            src = s.source();
        }
        panic!("server not reached: {chain}");
    }
}

#[tokio::test]
async fn a_document_signed_by_the_throwaway_key_is_deleted_by_it() {
    let Ok(server) = std::env::var("HUSHROOM_REAL_MEDIA_SERVER") else {
        eprintln!("HUSHROOM_REAL_MEDIA_SERVER not set: skipped");
        return;
    };
    let server = server.trim_end_matches('/').to_string();
    let keys = NostrKeys::generate();
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let doc = Document::Meta(MetaDocument::new(Vec::new(), now_ms));
    let sealed = DekSeal::generate().seal(&doc.to_json()).unwrap();
    let address = document_address(&sealed);

    let blossom = BlossomClient::new().unwrap();
    let http = reqwest::Client::new();
    match http.get(&server).send().await {
        Ok(r) => eprintln!("server: {}", r.status()),
        Err(e) => {
            let mut chain = format!("{e}");
            let mut src = std::error::Error::source(&e);
            while let Some(s) = src {
                chain.push_str(&format!(" <- {s}"));
                src = s.source();
            }
            panic!("server not reached: {chain}");
        }
    }
    let uploaded = blossom
        .upload_signed_by(&server, sealed.as_bytes(), &keys)
        .await;
    eprintln!("upload: {uploaded:?}");
    uploaded.expect("upload");

    let before = http
        .get(format!("{server}/{address}"))
        .send()
        .await
        .unwrap()
        .status()
        .as_u16();
    eprintln!("GET before delete: {before}");

    let auth = BlossomClient::auth_event(
        &keys,
        "delete",
        &server,
        Some(&address),
        "Delete a document",
    )
    .unwrap();
    let res = http
        .delete(format!("{server}/{address}"))
        .header("Authorization", BlossomClient::auth_header(&auth))
        .send()
        .await
        .unwrap();
    let deleted = res.status().as_u16();
    let body = res.text().await.unwrap_or_default();
    eprintln!(
        "DELETE: {deleted} {}",
        body.chars().take(200).collect::<String>()
    );

    let after = http
        .get(format!("{server}/{address}"))
        .send()
        .await
        .unwrap()
        .status()
        .as_u16();
    eprintln!("GET after delete: {after}");

    assert_eq!(before, 200, "the document was not there after the upload");
    assert!((200..300).contains(&deleted), "delete refused: {deleted}");
    assert_eq!(after, 404, "the document is still there");
}
