//! Events a message's text refers to: `note1…`, `nevent1…` and `naddr1…`,
//! written bare or after `nostr:`.
//!
//! [`find`] says where in a text they are. [`fetch`] gets one from relays, of
//! whatever kind it is, and keeps the few things a card about it shows.
//!
//! Who is asked matters, because asking tells a relay that this address wants
//! that event, now. The relays this account already asks about people are
//! asked first. The relays a reference names were chosen by whoever wrote the
//! message, so they are asked only when the first ones do not have the event,
//! and only a few of them. The pool passed in should have no signer: one with
//! a signer answers a relay's `AUTH` and so hands the relay this account's
//! public key.

use std::{ops::Range, time::Duration};

use crate::nostr::{
    event::{Filter, NostrEvent},
    nip19::{EventRef, Naddr, decode_note},
    relay::{RelayPool, normalize_relays, query_relays},
};

/// How many of the relays a reference names are asked.
pub const NAMED_RELAYS_ASKED: usize = 3;
/// The most a kept event's text may be. An article can run to megabytes; a
/// card shows a few lines.
pub const KEPT_TEXT: usize = 4_000;
/// The most pictures and videos kept of one event.
pub const KEPT_MEDIA: usize = 8;
const KEPT_TAG: usize = 400;

const BECH32_DATA_CHARS: &str = "023456789acdefghjklmnpqrstuvwxyz";
/// The longest reference looked at. A `nevent` with three relays is under
/// 300 characters; past this a token is something else.
const LONGEST: usize = 1_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// One event, by its id.
    Event(EventRef),
    /// The newest event at an address: a kind, its author and a name.
    Address(Naddr),
}

impl Target {
    /// What tells one referred-to event from another.
    pub fn key(&self) -> String {
        match self {
            Self::Event(event) => event.id_hex.to_ascii_lowercase(),
            Self::Address(address) => format!(
                "{}:{}:{}",
                address.kind,
                address.pubkey_hex.to_ascii_lowercase(),
                address.identifier
            ),
        }
    }

    /// The kind, where the reference says it. An address always does.
    pub fn kind(&self) -> Option<u32> {
        match self {
            Self::Event(event) => event.kind,
            Self::Address(address) => Some(address.kind),
        }
    }

    fn named_relays(&self) -> &[String] {
        match self {
            Self::Event(event) => &event.relays,
            Self::Address(address) => &address.relays,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    /// Where it is in the text, with its `nostr:` when it has one.
    pub range: Range<usize>,
    /// The `note1…`, `nevent1…` or `naddr1…` itself, in lower case.
    pub token: String,
    pub target: Target,
}

impl Reference {
    /// A short form to show in place of the whole of it: its kind and its
    /// last characters.
    pub fn short(&self) -> String {
        let (prefix, data) = self.token.split_once('1').unwrap_or(("", &self.token));
        let tail = &data[data.len().saturating_sub(8)..];
        format!("{prefix}1…{tail}")
    }
}

/// The references in `text`, in order. One that is part of a web address, or
/// that does not decode, is not one.
pub fn find(text: &str) -> Vec<Reference> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        // Every reference starts with `n`, of `nostr:` or of its own prefix.
        if !matches!(bytes[at], b'n' | b'N') {
            at += 1;
            continue;
        }
        let before = text[..at].chars().next_back();
        match reference_at(text, at, before) {
            Some(reference) => {
                at = reference.range.end;
                found.push(reference);
            }
            None => at += 1,
        }
    }
    found
}

fn reference_at(text: &str, at: usize, before: Option<char>) -> Option<Reference> {
    let rest = &text[at..];
    let scheme = rest
        .get(..6)
        .is_some_and(|start| start.eq_ignore_ascii_case("nostr:"));
    // After `nostr:` it is a reference whatever is in front, short of a
    // letter or digit. Bare, it must not be the tail of a web address or of
    // another word.
    let starts_a_word = match before {
        None => true,
        Some(c) if c.is_alphanumeric() => false,
        Some(c) => {
            scheme
                || !matches!(
                    c,
                    '/' | ':' | '.' | '=' | '_' | '-' | '@' | '#' | '%' | '&' | '?'
                )
        }
    };
    if !starts_a_word {
        return None;
    }
    let token_at = if scheme { 6 } else { 0 };
    let token = &rest[token_at..];
    let prefix = ["nevent1", "naddr1", "note1"].into_iter().find(|prefix| {
        token
            .get(..prefix.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
    })?;
    let data = token[prefix.len()..]
        .bytes()
        .take(LONGEST)
        .take_while(|byte| BECH32_DATA_CHARS.contains(byte.to_ascii_lowercase() as char))
        .count();
    if data == 0 {
        return None;
    }
    let token = token[..prefix.len() + data].to_ascii_lowercase();
    let target = match prefix {
        "note1" => Target::Event(EventRef {
            id_hex: decode_note(&token)?,
            relays: Vec::new(),
            author_hex: None,
            kind: None,
        }),
        "nevent1" => {
            let mut event = EventRef::decode(&token)?;
            event.relays = normalize_relays(&event.relays);
            Target::Event(event)
        }
        _ => {
            let mut address = Naddr::decode(&token)?;
            address.relays = normalize_relays(&address.relays);
            Target::Address(address)
        }
    };
    Some(Reference {
        range: at..at + token_at + token.len(),
        token,
        target,
    })
}

/// What is kept of an event a message refers to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Referenced {
    pub event_id: String,
    pub author_pubkey: String,
    pub kind: u16,
    pub created_at: i64,
    /// The event's text, cut to [`KEPT_TEXT`].
    pub content: String,
    /// Its `title`, `name` or `subject` tag.
    pub title: Option<String>,
    /// Its `summary` or `description` tag.
    pub summary: Option<String>,
    /// Its `alt` tag: what an event of a kind a reader may not know is, in
    /// words.
    pub alt: Option<String>,
    /// The pictures and videos it shows, in the order it shows them.
    pub media: Vec<LinkedMedia>,
}

/// A picture or video an event shows: a file on the web, in the open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkedMedia {
    /// An `https` address at a public host.
    pub url: String,
    /// `image/…` or `video/…`.
    pub mime: String,
    pub dimensions: Option<(u32, u32)>,
    pub alt: Option<String>,
}

impl LinkedMedia {
    pub fn is_video(&self) -> bool {
        self.mime.starts_with("video/")
    }

    /// The file's name, as the address ends.
    pub fn name(&self) -> String {
        let path = self.url.split(['?', '#']).next().unwrap_or("");
        match path.rsplit('/').next() {
            Some(name) if !name.is_empty() && !name.contains(':') => cut(name, 120),
            _ if self.is_video() => "video".to_owned(),
            _ => "image".to_owned(),
        }
    }
}

/// What kind of file an address ends as, by the kinds shown here.
fn mime_of(address: &str) -> Option<&'static str> {
    let path = address.split(['?', '#']).next().unwrap_or("");
    let (_, ending) = path.rsplit_once('.')?;
    Some(match ending.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        _ => return None,
    })
}

/// The whitespace-separated addresses in `text`, without the punctuation
/// prose commonly puts around one.
fn text_addresses(text: &str) -> impl Iterator<Item = &str> + '_ {
    text.split_whitespace().map(|word| {
        word.trim_start_matches(['(', '<', '['])
            .trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '>', ']', '"', '\''])
    })
}

fn take_linked(media: &mut Vec<LinkedMedia>, one: LinkedMedia) {
    let shown = one.mime.starts_with("image/") || one.mime.starts_with("video/");
    if shown
        && media.len() < KEPT_MEDIA
        && one.url.len() <= 2_000
        && public_https(&one.url)
        && !media.iter().any(|had| had.url == one.url)
    {
        media.push(one);
    }
}

/// The pictures and videos bare public web addresses in `text` show, in the
/// order they appear. Their endings say what they are; no other page is asked
/// first, so an address that only serves a video or picture without naming it
/// in its path stays text.
pub fn media_in_text(text: &str) -> Vec<LinkedMedia> {
    let mut media = Vec::new();
    for address in text_addresses(text) {
        if let Some(mime) = mime_of(address) {
            take_linked(
                &mut media,
                LinkedMedia {
                    url: address.to_owned(),
                    mime: mime.to_owned(),
                    dimensions: None,
                    alt: None,
                },
            );
        }
    }
    media
}

/// The pictures and videos `event` shows: the addresses in its text that are
/// one, then the ones only its `imeta` tags name, then an article's `image`.
/// An `imeta` tag says of an address what kind of file it is and how large it
/// shows; without one the address's ending says.
fn media_of(event: &NostrEvent) -> Vec<LinkedMedia> {
    let mut described: Vec<LinkedMedia> = Vec::new();
    for tag in event
        .tags
        .iter()
        .filter(|tag| tag.first().is_some_and(|name| name == "imeta"))
    {
        let field = |name: &str| {
            tag[1..]
                .iter()
                .find_map(|entry| entry.strip_prefix(name)?.strip_prefix(' '))
                .map(str::trim)
                .filter(|value| !value.is_empty())
        };
        let Some(url) = field("url") else {
            continue;
        };
        let mime = field("m")
            .map(str::to_ascii_lowercase)
            .or_else(|| mime_of(url).map(str::to_owned))
            .unwrap_or_default();
        let dimensions = field("dim").and_then(|dim| {
            let (width, height) = dim.split_once('x')?;
            Some((width.parse().ok()?, height.parse().ok()?))
        });
        described.push(LinkedMedia {
            url: url.to_owned(),
            mime,
            dimensions: dimensions.filter(|(width, height)| *width > 0 && *height > 0),
            alt: field("alt").map(|alt| cut(alt, KEPT_TAG)),
        });
    }

    let in_text = text_addresses(&event.content);
    let mut media: Vec<LinkedMedia> = Vec::new();
    let mut take = |one: LinkedMedia| take_linked(&mut media, one);
    for address in in_text {
        if let Some(one) = described.iter().find(|one| one.url == address) {
            take(one.clone());
        } else if let Some(mime) = mime_of(address) {
            take(LinkedMedia {
                url: address.to_owned(),
                mime: mime.to_owned(),
                dimensions: None,
                alt: None,
            });
        }
    }
    for one in &described {
        take(one.clone());
    }
    if let Some(cover) = event.first_tag_value("image").map(str::trim)
        && let Some(mime) = mime_of(cover)
    {
        take(LinkedMedia {
            url: cover.to_owned(),
            mime: mime.to_owned(),
            dimensions: None,
            alt: None,
        });
    }
    media
}

impl Referenced {
    pub fn of(event: &NostrEvent) -> Self {
        let tag = |names: &[&str]| {
            names
                .iter()
                .filter_map(|name| event.first_tag_value(name))
                .map(str::trim)
                .find(|value| !value.is_empty())
                .map(|value| cut(value, KEPT_TAG))
        };
        Self {
            event_id: event.id.clone(),
            author_pubkey: event.pubkey.clone(),
            kind: event.kind,
            created_at: event.created_at,
            content: cut(&event.content, KEPT_TEXT),
            title: tag(&["title", "name", "subject"]),
            summary: tag(&["summary", "description"]),
            alt: tag(&["alt"]),
            media: media_of(event),
        }
    }
}

fn cut(text: &str, chars: usize) -> String {
    match text.char_indices().nth(chars) {
        Some((end, _)) => text[..end].to_owned(),
        None => text.to_owned(),
    }
}

/// Whether a relay a reference names is one to connect to unasked: over TLS,
/// and by a name out on the internet. A message must not be able to point
/// this computer at itself or at the network it is on.
fn public(relay: &str) -> bool {
    relay
        .strip_prefix("wss://")
        .is_some_and(names_a_public_host)
}

/// The same of a web address: `https` and a name out on the internet.
pub fn public_https(address: &str) -> bool {
    address
        .get(..8)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"))
        && names_a_public_host(&address[8..])
}

/// Whether what follows an address's scheme begins with a host that is a
/// name, with a top-level domain, and not one kept for inside a network.
fn names_a_public_host(rest: &str) -> bool {
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') || authority.starts_with('[') {
        return false;
    }
    let host = authority
        .rsplit_once(':')
        .map_or(authority, |(host, _port)| host)
        .to_ascii_lowercase();
    let named = host.contains('.')
        && host
            .rsplit('.')
            .next()
            .is_some_and(|top| top.chars().any(|c| c.is_ascii_alphabetic()));
    named
        && !["localhost", "local", "internal", "lan", "home", "onion"]
            .iter()
            .any(|inside| host == *inside || host.ends_with(&format!(".{inside}")))
}

/// The relays to ask, in the order to ask them: `known` together, then the
/// first few public ones the reference names that are not among them.
pub fn asked(target: &Target, known: &[String]) -> [Vec<String>; 2] {
    let known = normalize_relays(known);
    let named = target
        .named_relays()
        .iter()
        .filter(|relay| public(relay) && !known.contains(relay))
        .take(NAMED_RELAYS_ASKED)
        .cloned()
        .collect();
    [known, named]
}

/// Gets what `target` refers to: from `known` relays if they have it, else
/// from the ones it names. Every event is checked against its id and its
/// signature before it is taken.
pub async fn fetch(pool: &RelayPool, target: &Target, known: &[String]) -> Option<Referenced> {
    fetch_from(pool, target, asked(target, known)).await
}

/// Asks each lot of relays in turn, and stops at the first that has it.
async fn fetch_from(
    pool: &RelayPool,
    target: &Target,
    in_turn: [Vec<String>; 2],
) -> Option<Referenced> {
    for relays in in_turn {
        if relays.is_empty() {
            continue;
        }
        if let Some(event) = ask(pool, target, &relays).await {
            return Some(Referenced::of(&event));
        }
    }
    None
}

async fn ask(pool: &RelayPool, target: &Target, relays: &[String]) -> Option<NostrEvent> {
    match target {
        Target::Event(event) => {
            let id = event.id_hex.to_ascii_lowercase();
            if id.len() != 64 {
                return None;
            }
            let answer = query_relays(
                pool,
                relays,
                Filter {
                    ids: Some(vec![id.clone()]),
                    limit: Some(1),
                    ..Default::default()
                },
                Duration::from_secs(5),
                Some(Duration::from_secs(1)),
            )
            .await;
            answer.events.into_iter().find(|event| event.id == id)
        }
        Target::Address(address) => {
            let kind = u16::try_from(address.kind).ok()?;
            pool.query_replaceable_with_answered(
                relays,
                &address.pubkey_hex,
                kind,
                &address.identifier,
                Duration::from_secs(5),
            )
            .await
            .ok()?
            .0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nostr::{NostrKeys, nip19::encode_note};
    use futures_util::{SinkExt, StreamExt};
    use serde_json::json;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use tokio_tungstenite::tungstenite::Message;

    fn note(byte: &str) -> (String, String) {
        let id = byte.repeat(32);
        (encode_note(&id).unwrap(), id)
    }

    fn nevent(byte: &str, relays: &[&str], kind: Option<u32>) -> (String, String) {
        let id = byte.repeat(32);
        let token = EventRef {
            id_hex: id.clone(),
            relays: relays.iter().map(|relay| relay.to_string()).collect(),
            author_hex: Some("22".repeat(32)),
            kind,
        }
        .encode()
        .unwrap();
        (token, id)
    }

    fn naddr(identifier: &str, relays: &[&str]) -> String {
        Naddr {
            kind: 30023,
            pubkey_hex: "44".repeat(32),
            identifier: identifier.into(),
            relays: relays.iter().map(|relay| relay.to_string()).collect(),
        }
        .encode()
        .unwrap()
    }

    fn event_id(reference: &Reference) -> &str {
        match &reference.target {
            Target::Event(event) => &event.id_hex,
            Target::Address(_) => panic!("an address"),
        }
    }

    #[test]
    fn notes_events_and_addresses_are_found_bare_or_after_the_scheme() {
        let (note, note_id) = note("11");
        let (plain, plain_id) = nevent("33", &[], Some(1));
        let (hinted, hinted_id) = nevent("55", &["wss://relay.hint.example/"], Some(30023));
        let article = naddr("on-keys", &["wss://articles.example"]);
        let text = format!(
            "See nostr:{note}, then {plain} and NoStR:{} ({article}).",
            hinted.to_ascii_uppercase()
        );
        let found = find(&text);
        assert_eq!(found.len(), 4);

        assert_eq!(event_id(&found[0]), note_id);
        assert_eq!(&text[found[0].range.clone()], format!("nostr:{note}"));
        assert_eq!(found[0].token, note);
        assert_eq!(found[0].target.kind(), None);

        assert_eq!(event_id(&found[1]), plain_id);
        assert_eq!(&text[found[1].range.clone()], plain);

        // Upper case is the same reference, and its relay is tidied.
        assert_eq!(event_id(&found[2]), hinted_id);
        assert_eq!(found[2].token, hinted);
        assert_eq!(found[2].target.kind(), Some(30023));
        assert_eq!(
            found[2].target.named_relays(),
            ["wss://relay.hint.example".to_string()]
        );

        let Target::Address(address) = &found[3].target else {
            panic!("an event");
        };
        assert_eq!(
            (address.kind, address.identifier.as_str()),
            (30023, "on-keys")
        );
        assert_eq!(&text[found[3].range.clone()], article);
        assert_eq!(
            found[3].target.key(),
            format!("30023:{}:on-keys", "44".repeat(32))
        );
    }

    #[test]
    fn what_is_part_of_an_address_or_a_word_or_does_not_decode_is_left() {
        let (note, _) = note("11");
        let (event, _) = nevent("33", &[], None);
        // A character changed: the checksum no longer holds.
        let broken = {
            let mut broken = note.clone().into_bytes();
            let last = broken.len() - 1;
            broken[last] = if broken[last] == b'q' { b'p' } else { b'q' };
            String::from_utf8(broken).unwrap()
        };
        for text in [
            format!("https://njump.me/{note}"),
            format!("https://example.com/?id={event}"),
            format!("x{note}"),
            format!("see_{event}"),
            broken,
            "note1".into(),
            "nostr:".into(),
            "nevent1 naddr1 note1!".into(),
            "an ordinary sentence, nothing in it".into(),
            String::new(),
        ] {
            assert_eq!(find(&text), [], "{text}");
        }
        // After `nostr:` the same characters in front do not matter.
        assert_eq!(find(&format!("re:nostr:{note}")).len(), 1);
        // Text that is not ASCII around one does not trip the scan.
        let found = find(&format!("₿ñ {note} ñ₿"));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].token, note);
    }

    #[test]
    fn a_short_form_keeps_the_kind_of_reference_and_its_end() {
        let (note, _) = note("11");
        let reference = &find(&note)[0];
        let short = reference.short();
        assert!(short.starts_with("note1…"), "{short}");
        assert!(note.ends_with(short.trim_start_matches("note1…")));
        assert_eq!(short.chars().count(), "note1…".chars().count() + 8);
    }

    #[test]
    fn known_relays_are_asked_first_and_only_a_few_named_ones_after() {
        let known = vec![
            "wss://known.example".to_string(),
            "wss://also.example/".to_string(),
        ];
        let (token, _) = nevent(
            "33",
            &[
                "wss://a.example",
                "wss://known.example",
                "wss://b.example",
                "wss://c.example",
                "wss://d.example",
            ],
            None,
        );
        let target = find(&token).remove(0).target;
        let [first, then] = asked(&target, &known);
        assert_eq!(first, ["wss://known.example", "wss://also.example"]);
        assert_eq!(
            then,
            ["wss://a.example", "wss://b.example", "wss://c.example"]
        );
        // Relays on this computer or its network, by number or without TLS,
        // are not asked whatever the reference says.
        let (token, _) = nevent(
            "33",
            &[
                "ws://plain.example",
                "wss://127.0.0.1:4848",
                "wss://192.168.1.1",
                "wss://[::1]:7777",
                "wss://localhost",
                "wss://printer.local",
                "wss://nas.lan:8443/path",
                "wss://user@inside.example",
                "wss://fine.example:8443/path",
            ],
            None,
        );
        let target = find(&token).remove(0).target;
        assert_eq!(asked(&target, &known)[1], ["wss://fine.example:8443/path"]);
        // A note names none, and with no known relays nobody is asked.
        let target = find(&note("11").0).remove(0).target;
        assert_eq!(asked(&target, &[]), [Vec::<String>::new(), Vec::new()]);
    }

    /// A relay on this computer that holds `events`, asks everyone who
    /// connects who they are, and counts what it is sent.
    struct Relay {
        url: String,
        asked: Arc<AtomicUsize>,
        told_who: Arc<AtomicUsize>,
    }

    async fn relay(events: Vec<NostrEvent>) -> Relay {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (asked, told_who) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (asks, tells) = (asked.clone(), told_who.clone());
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (events, asks, tells) = (events.clone(), asks.clone(), tells.clone());
                tokio::spawn(async move {
                    let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else {
                        return;
                    };
                    let say = |value: serde_json::Value| Message::Text(value.to_string().into());
                    let _ = ws.send(say(json!(["AUTH", "who-is-there"]))).await;
                    while let Some(Ok(message)) = ws.next().await {
                        let Ok(text) = message.to_text() else {
                            continue;
                        };
                        let Ok(parts) = serde_json::from_str::<Vec<serde_json::Value>>(text) else {
                            continue;
                        };
                        match parts.first().and_then(|kind| kind.as_str()) {
                            Some("REQ") => {
                                asks.fetch_add(1, Ordering::Relaxed);
                                let (sub, filter) = (&parts[1], &parts[2]);
                                let has = |field: &str, value: &str| {
                                    filter[field]
                                        .as_array()
                                        .is_some_and(|all| all.iter().any(|one| one == value))
                                };
                                for event in &events {
                                    let by_id = has("ids", &event.id);
                                    let by_address = filter["kinds"]
                                        .as_array()
                                        .is_some_and(|kinds| kinds.contains(&json!(event.kind)))
                                        && has("authors", &event.pubkey)
                                        && has("#d", event.d_tag());
                                    if by_id || by_address {
                                        let _ = ws.send(say(json!(["EVENT", sub, event]))).await;
                                    }
                                }
                                let _ = ws.send(say(json!(["EOSE", sub]))).await;
                            }
                            Some("AUTH") => {
                                tells.fetch_add(1, Ordering::Relaxed);
                                let id = parts[1]["id"].clone();
                                let _ = ws.send(say(json!(["OK", id, true, ""]))).await;
                            }
                            _ => {}
                        }
                    }
                });
            }
        });
        Relay {
            url,
            asked,
            told_who,
        }
    }

    fn count(counter: &AtomicUsize) -> usize {
        counter.load(Ordering::Relaxed)
    }

    #[tokio::test]
    async fn an_event_comes_from_the_first_relays_that_have_it_and_no_one_is_told_who_asks() {
        let author = NostrKeys::generate();
        let note = NostrEvent::build_signed(&author, 1_700_000_000, 1, vec![], "gm").unwrap();
        let article = |at: i64, text: &str| {
            NostrEvent::build_signed(
                &author,
                at,
                30023,
                vec![
                    vec!["d".into(), "on-keys".into()],
                    vec!["title".into(), "On keys".into()],
                ],
                text,
            )
            .unwrap()
        };
        let (older, newer) = (
            article(1_700_000_100, "first"),
            article(1_700_000_200, "second"),
        );
        // Signed by someone, but not the event this id names.
        let mut forged =
            NostrEvent::build_signed(&author, 1_700_000_300, 1, vec![], "not it").unwrap();
        let wanted = "ab".repeat(32);
        forged.id = wanted.clone();

        let known = relay(vec![note.clone()]).await;
        let named = relay(vec![note.clone(), older, newer.clone(), forged]).await;
        let empty = relay(vec![]).await;
        let pool = RelayPool::new(None);
        let event = |id: &str| {
            Target::Event(EventRef {
                id_hex: id.into(),
                relays: vec![],
                author_hex: None,
                kind: None,
            })
        };
        let lots = || [vec![known.url.clone()], vec![named.url.clone()]];

        // The known relay has the note: the named one is never asked.
        let found = fetch_from(&pool, &event(&note.id), lots()).await.unwrap();
        assert_eq!((found.kind, found.content.as_str()), (1, "gm"));
        assert_eq!(found.author_pubkey, author.public_key_hex());
        assert_eq!((count(&known.asked), count(&named.asked)), (1, 0));

        // It has no article: the named one is asked, and gives the newest.
        let address = Target::Address(Naddr {
            kind: 30023,
            pubkey_hex: author.public_key_hex().to_string(),
            identifier: "on-keys".into(),
            relays: vec![],
        });
        let found = fetch_from(&pool, &address, lots()).await.unwrap();
        assert_eq!(found.event_id, newer.id);
        assert_eq!(
            (found.title.as_deref(), found.content.as_str()),
            (Some("On keys"), "second")
        );
        assert_eq!((count(&known.asked), count(&named.asked)), (2, 1));

        // An event that is not what its id says is not taken, and one that
        // nobody has is not found.
        assert_eq!(fetch_from(&pool, &event(&wanted), lots()).await, None);
        let nowhere = [vec![empty.url.clone()], vec![]];
        assert_eq!(fetch_from(&pool, &event(&note.id), nowhere).await, None);
        assert_eq!(count(&empty.asked), 1);

        // Each relay asked who was there. With no signer, none was told.
        assert_eq!(
            [&known, &named, &empty].map(|relay| count(&relay.told_who)),
            [0, 0, 0]
        );
        // The same question through a pool that can sign is answered, which
        // is why this is not done through the account's own.
        let signing = RelayPool::new(Some(Arc::new(NostrKeys::generate())));
        let lone = relay(vec![note.clone()]).await;
        let lot = [vec![lone.url.clone()], vec![]];
        assert!(fetch_from(&signing, &event(&note.id), lot).await.is_some());
        for _ in 0..100 {
            if count(&lone.told_who) > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(count(&lone.told_who), 1);
    }

    #[test]
    fn bare_media_addresses_are_public_https_and_keep_their_order() {
        let media = media_in_text(
            "watch https://media.example/clip.MP4?x=1, then (https://pics.example/a.webp) \
             again https://media.example/clip.MP4?x=1 http://plain.example/b.gif \
             https://nas.lan/c.png https://site.example/page.html",
        );
        let seen: Vec<_> = media
            .iter()
            .map(|one| (one.url.as_str(), one.mime.as_str(), one.is_video()))
            .collect();
        assert_eq!(
            seen,
            [
                ("https://media.example/clip.MP4?x=1", "video/mp4", true),
                ("https://pics.example/a.webp", "image/webp", false),
            ]
        );
        assert_eq!(media[0].name(), "clip.MP4");
    }

    #[test]
    fn an_events_pictures_and_videos_are_the_public_ones_it_shows_in_its_order() {
        let event = |kind: u16, tags: Vec<Vec<&str>>, content: &str| NostrEvent {
            id: "aa".repeat(32),
            pubkey: "bb".repeat(32),
            created_at: 1_700_000_000,
            kind,
            tags: tags
                .into_iter()
                .map(|tag| tag.into_iter().map(str::to_owned).collect())
                .collect(),
            content: content.into(),
            sig: String::new(),
            raw_json: None,
        };
        let note = event(
            1,
            vec![
                vec![
                    "imeta",
                    "url https://media.example/abc123",
                    "m video/mp4",
                    "dim 1280x720",
                    "alt A talk",
                ],
                vec![
                    "imeta",
                    "url https://media.example/only-tagged.PNG",
                    "dim 0x10",
                ],
                vec!["imeta", "m image/png"],
                vec![
                    "imeta",
                    "url https://media.example/notes.pdf",
                    "m application/pdf",
                ],
            ],
            "look (https://pics.example/a.JPG?size=big), then https://media.example/abc123 \
             and https://pics.example/a.JPG?size=big again. Not these: \
             http://plain.example/b.png https://127.0.0.1/c.png https://nas.lan/d.png \
             https://site.example/page.html https://site.example/",
        );
        let media = Referenced::of(&note).media;
        let seen: Vec<_> = media
            .iter()
            .map(|one| (one.url.as_str(), one.mime.as_str(), one.dimensions))
            .collect();
        assert_eq!(
            seen,
            [
                ("https://pics.example/a.JPG?size=big", "image/jpeg", None),
                // No ending says what this is; its tag does.
                (
                    "https://media.example/abc123",
                    "video/mp4",
                    Some((1280, 720))
                ),
                // Not in the text: after the ones that are.
                ("https://media.example/only-tagged.PNG", "image/png", None),
            ]
        );
        assert_eq!(media[1].alt.as_deref(), Some("A talk"));
        assert!(media[1].is_video() && !media[0].is_video());
        assert_eq!(
            media.iter().map(LinkedMedia::name).collect::<Vec<_>>(),
            ["a.JPG", "abc123", "only-tagged.PNG"]
        );

        // An article's cover comes last, and no more than a few are kept.
        let article = event(
            30023,
            vec![vec!["image", "https://pics.example/cover.webp"]],
            "https://pics.example/in-text.gif",
        );
        let urls = |event: &NostrEvent| -> Vec<String> {
            Referenced::of(event)
                .media
                .into_iter()
                .map(|one| one.url)
                .collect()
        };
        assert_eq!(
            urls(&article),
            [
                "https://pics.example/in-text.gif",
                "https://pics.example/cover.webp"
            ]
        );
        let many: String = (0..20)
            .map(|n| format!("https://pics.example/{n}.png "))
            .collect();
        assert_eq!(urls(&event(1, vec![], &many)).len(), KEPT_MEDIA);
        assert!(urls(&event(1, vec![], "no pictures here")).is_empty());
    }

    #[test]
    fn what_is_kept_of_an_event_is_its_text_and_a_few_tags_cut_to_size() {
        let event = NostrEvent {
            id: "aa".repeat(32),
            pubkey: "bb".repeat(32),
            created_at: 1_700_000_000,
            kind: 30023,
            tags: vec![
                vec!["d".into(), "on-keys".into()],
                vec!["title".into(), "  ".into()],
                vec!["name".into(), " On keys ".into()],
                vec!["summary".into(), "é".repeat(KEPT_TAG + 50)],
                vec!["alt".into()],
            ],
            content: "₿".repeat(KEPT_TEXT + 10),
            sig: String::new(),
            raw_json: None,
        };
        let kept = Referenced::of(&event);
        assert_eq!(kept.kind, 30023);
        // An empty title is passed over for the next tag that says it.
        assert_eq!(kept.title.as_deref(), Some("On keys"));
        assert_eq!(kept.summary.unwrap().chars().count(), KEPT_TAG);
        assert_eq!(kept.alt, None);
        assert_eq!(kept.content.chars().count(), KEPT_TEXT);
    }
}
