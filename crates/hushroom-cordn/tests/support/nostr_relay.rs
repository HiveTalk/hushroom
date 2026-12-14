//! A Nostr relay small enough to read, for tests where two programs have to
//! meet over a real WebSocket.
//!
//! It keeps every stored event in memory, answers `REQ` with what matches and
//! then with what arrives, and says `OK` to every `EVENT`. Events of the
//! ephemeral kinds are passed on but not kept, as a relay does. It checks no
//! signatures and asks for no sign-in: it is the meeting place, not the thing
//! under test.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use tokio_tungstenite::tungstenite::Message;

struct Shared {
    stored: Mutex<Vec<Arc<Value>>>,
    live: broadcast::Sender<Arc<Value>>,
    /// Keeps what it is sent without saying `OK`, as a slow relay seems.
    quiet: Arc<AtomicBool>,
}

/// Starts the relay on a free local port and gives its `ws://` address. It
/// runs until the test's runtime ends.
#[allow(dead_code)]
pub async fn start() -> String {
    start_switchable().await.0
}

/// [`start`], with a switch that, while on, has the relay keep the events
/// it is sent without answering `OK`.
pub async fn start_switchable() -> (String, Arc<AtomicBool>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let quiet = Arc::new(AtomicBool::new(false));
    let shared = Arc::new(Shared {
        stored: Mutex::new(Vec::new()),
        live: broadcast::channel(4096).0,
        quiet: quiet.clone(),
    });
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let shared = shared.clone();
            tokio::spawn(async move {
                if let Ok(ws) = tokio_tungstenite::accept_async(stream).await {
                    serve(ws, shared).await;
                }
            });
        }
    });
    (format!("ws://{addr}"), quiet)
}

async fn serve(ws: tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>, shared: Arc<Shared>) {
    let (mut tx, mut rx) = ws.split();
    let mut live = shared.live.subscribe();
    let mut subscriptions: HashMap<String, Vec<Value>> = HashMap::new();
    loop {
        tokio::select! {
            frame = rx.next() => {
                let text = match frame {
                    Some(Ok(Message::Text(text))) => text.to_string(),
                    Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Binary(_))) => continue,
                    _ => return,
                };
                let Ok(Value::Array(parts)) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                let mut replies = Vec::new();
                match parts.first().and_then(Value::as_str) {
                    Some("EVENT") if parts.len() >= 2 => {
                        let event = Arc::new(parts[1].clone());
                        let id = event["id"].as_str().unwrap_or_default().to_string();
                        let fresh = {
                            let mut stored = shared.stored.lock().unwrap();
                            let known = stored.iter().any(|e| e["id"] == event["id"]);
                            if !known && !is_ephemeral(&event) {
                                stored.push(event.clone());
                            }
                            !known
                        };
                        if fresh {
                            let _ = shared.live.send(event);
                        }
                        if !shared.quiet.load(Ordering::SeqCst) {
                            replies.push(json!(["OK", id, true, ""]));
                        }
                    }
                    Some("REQ") if parts.len() >= 2 => {
                        let sub = parts[1].as_str().unwrap_or_default().to_string();
                        let filters: Vec<Value> = parts[2..].to_vec();
                        let stored = shared.stored.lock().unwrap().clone();
                        for filter in &filters {
                            let mut hits: Vec<&Arc<Value>> =
                                stored.iter().filter(|e| matches(filter, e)).collect();
                            if let Some(limit) = filter["limit"].as_u64() {
                                hits.sort_by_key(|e| std::cmp::Reverse(e["created_at"].as_i64()));
                                hits.truncate(limit as usize);
                            }
                            for event in hits {
                                replies.push(json!(["EVENT", sub, **event]));
                            }
                        }
                        replies.push(json!(["EOSE", sub]));
                        subscriptions.insert(sub, filters);
                    }
                    Some("CLOSE") if parts.len() >= 2 => {
                        subscriptions.remove(parts[1].as_str().unwrap_or_default());
                    }
                    _ => {}
                }
                for reply in replies {
                    if tx.send(Message::Text(reply.to_string().into())).await.is_err() {
                        return;
                    }
                }
            }
            event = live.recv() => {
                let event = match event {
                    Ok(event) => event,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => return,
                };
                for (sub, filters) in &subscriptions {
                    if filters.iter().any(|filter| matches(filter, &event)) {
                        let frame = json!(["EVENT", sub, *event]).to_string();
                        if tx.send(Message::Text(frame.into())).await.is_err() {
                            return;
                        }
                    }
                }
            }
        }
    }
}

fn is_ephemeral(event: &Value) -> bool {
    matches!(event["kind"].as_u64(), Some(20_000..30_000))
}

/// Whether the event passes a NIP-01 filter: every condition the filter
/// names has to hold.
fn matches(filter: &Value, event: &Value) -> bool {
    let Some(filter) = filter.as_object() else {
        return false;
    };
    let one_of =
        |wanted: &Value, have: &Value| wanted.as_array().is_some_and(|list| list.contains(have));
    filter.iter().all(|(key, wanted)| match key.as_str() {
        "ids" => one_of(wanted, &event["id"]),
        "authors" => one_of(wanted, &event["pubkey"]),
        "kinds" => one_of(wanted, &event["kind"]),
        "since" => event["created_at"].as_i64() >= wanted.as_i64(),
        "until" => event["created_at"].as_i64() <= wanted.as_i64(),
        "limit" | "search" => true,
        tag if tag.len() == 2 && tag.starts_with('#') => {
            let name = &tag[1..];
            event["tags"]
                .as_array()
                .is_some_and(|tags| tags.iter().any(|t| t[0] == name && one_of(wanted, &t[1])))
        }
        _ => true,
    })
}
