//! GIF search through gifs.nostr.build, for the composer's GIFs tab.
//!
//! The API knows this program by its User-Agent, `Hushroom/<version>`,
//! which nostr.build approved for it: no key ships in the program. A search
//! sends the words typed and nothing about the account. Only addresses on
//! `https://gifs.nostr.build/` are shown or put in a message, as the API's
//! guide asks, and the picker credits nostr.build, a condition of its use.
//!
//! Picking a GIF puts its address in the message, as cordn.net does; the
//! message shows it as a picture wherever bare picture addresses show.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use hushroom_core::chat::Picture;
use serde::Deserialize;

const SEARCH: &str = "https://gifs.nostr.build/api/v1/search";
const MEDIA: &str = "https://gifs.nostr.build/";
/// Where the credit the picker shows leads.
pub const CREDIT_URL: &str = "https://nostr.build";
/// Shown when nothing is typed: the API has no list of popular GIFs, so
/// these stand in for one, as on cordn.net. The first is searched then.
pub const STARTERS: [&str; 8] = [
    "gm", "lol", "yes", "wow", "applause", "facepalm", "love", "fire",
];
/// How long typing has to pause before a search is sent.
pub const DEBOUNCE: Duration = Duration::from_millis(250);
/// GIFs asked for in one search.
const RESULTS: &str = "24";
/// The longest query sent.
const QUERY_MOST: usize = 100;
/// The largest preview fetched; the ones asked for are about 100 KB.
const PREVIEW_MOST: u64 = 2 * 1024 * 1024;
/// The size a tile's picture is decoded to fit: twice the tile, for sharp
/// screens. The previews asked for are 192 pixels, so they keep their size.
const PREVIEW_WIDTH: u32 = 228;
const PREVIEW_HEIGHT: u32 = 172;

/// The query `raw` asks for: trimmed and cut short, or none when it's blank
/// or one Latin letter, which would only spend the shared rate limit. A
/// single emoji or other character is a search.
pub fn normalize_query(raw: &str) -> Option<String> {
    let query: String = raw.trim().chars().take(QUERY_MOST).collect();
    let mut chars = query.chars();
    match (chars.next(), chars.next()) {
        (None, _) => None,
        (Some(c), None) if c.is_ascii_alphabetic() => None,
        _ => Some(query),
    }
}

/// What a search box holding `raw` searches for: its query, or the first
/// starter when it has none.
pub fn effective_query(raw: &str) -> String {
    normalize_query(raw).unwrap_or_else(|| STARTERS[0].to_owned())
}

/// Whether `url` is on gifs.nostr.build, the only place shown or sent.
pub fn is_gifs_media(url: &str) -> bool {
    url.len() > MEDIA.len()
        && url.starts_with(MEDIA)
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// One GIF a search found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GifHit {
    /// The GIF itself: what goes in the message.
    pub url: String,
    pub title: String,
    /// A small moving copy for its tile, or a still one.
    pub preview: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchError {
    /// Too many searches from this address for now. Not retried: asking
    /// again only extends the wait.
    RateLimited,
    Unavailable(String),
}

#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    items: Vec<Item>,
}

#[derive(Deserialize)]
struct Item {
    url: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    previews: Option<Previews>,
}

#[derive(Deserialize)]
struct Previews {
    #[serde(default)]
    medium: Option<Preview>,
}

#[derive(Deserialize)]
struct Preview {
    #[serde(default)]
    animated: Option<String>,
    #[serde(default)]
    still: Option<String>,
}

/// The GIFs in a search's answer, leaving out any not on gifs.nostr.build.
pub fn parse(body: &[u8]) -> Result<Vec<GifHit>, String> {
    let answer: Answer = serde_json::from_slice(body).map_err(|error| error.to_string())?;
    Ok(answer
        .items
        .into_iter()
        .filter(|item| is_gifs_media(&item.url))
        .map(|item| {
            let medium = item.previews.and_then(|p| p.medium);
            let preview = medium
                .and_then(|m| {
                    [m.animated, m.still]
                        .into_iter()
                        .flatten()
                        .find(|url| is_gifs_media(url))
                })
                .unwrap_or_else(|| item.url.clone());
            GifHit {
                title: item.title.trim().chars().take(200).collect(),
                url: item.url,
                preview,
            }
        })
        .collect())
}

/// One client for every search and preview, so they share a connection.
fn client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client);
    }
    let made = crate::update::client()?;
    Ok(CLIENT.get_or_init(|| made))
}

/// Searches gifs.nostr.build for `query`.
pub async fn search(query: String) -> Result<Vec<GifHit>, SearchError> {
    let unavailable = |error: String| SearchError::Unavailable(error);
    let address =
        reqwest::Url::parse_with_params(SEARCH, [("q", query.as_str()), ("limit", RESULTS)])
            .map_err(|error| unavailable(error.to_string()))?;
    let answer = client()
        .map_err(unavailable)?
        .get(address)
        .header("Accept", "application/json")
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|error| unavailable(error.without_url().to_string()))?;
    let status = answer.status();
    if status.as_u16() == 429 {
        return Err(SearchError::RateLimited);
    }
    if !status.is_success() {
        return Err(unavailable(format!(
            "the server answered {}",
            status.as_u16()
        )));
    }
    let body = answer
        .bytes()
        .await
        .map_err(|error| unavailable(error.without_url().to_string()))?;
    parse(&body).map_err(unavailable)
}

/// A tile's preview, fetched and decoded to tile size; none when it can't be.
pub async fn preview(url: String) -> Option<Picture> {
    if !is_gifs_media(&url) {
        return None;
    }
    let mut answer = client()
        .ok()?
        .get(url.as_str())
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .ok()?;
    if !answer.status().is_success() || answer.content_length().is_some_and(|n| n > PREVIEW_MOST) {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = answer.chunk().await.ok()? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() as u64 > PREVIEW_MOST {
            return None;
        }
    }
    tokio::task::spawn_blocking(move || {
        hushroom_core::chat::decode_picture(&bytes, PREVIEW_WIDTH, PREVIEW_HEIGHT)
    })
    .await
    .ok()
    .flatten()
}

/// Where the GIFs tab's search is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchState {
    #[default]
    Idle,
    Searching,
    Done,
    RateLimited,
    Failed,
}

/// A GIF found, with its preview once that is here.
pub struct GifTile {
    pub hit: GifHit,
    pub picture: Option<Arc<Picture>>,
    /// Its preview could not be had: the tile shows its title.
    pub picture_failed: bool,
}

/// The GIFs tab's search: what was last asked for and what came back. The
/// last answer is kept while the picker is closed, so opening it again on
/// the same words asks nothing.
#[derive(Default)]
pub struct GifSearch {
    /// The query last asked for.
    pub wanted: String,
    request: u64,
    pub state: SearchState,
    pub tiles: Vec<GifTile>,
}

impl GifSearch {
    /// Asks for `query`, unless it is what was last asked for: the number
    /// of the request it starts. A failed search is asked again only by
    /// [`Self::retry`], so nothing retries by itself.
    pub fn want(&mut self, query: String) -> Option<u64> {
        if query == self.wanted && self.state != SearchState::Idle {
            return None;
        }
        self.wanted = query;
        self.request += 1;
        self.state = SearchState::Searching;
        Some(self.request)
    }

    /// Asks for the last query again, after it failed.
    pub fn retry(&mut self) -> Option<u64> {
        (self.state == SearchState::Failed).then(|| {
            self.request += 1;
            self.state = SearchState::Searching;
            self.request
        })
    }

    /// Whether `request` is the latest: an older one's answer is dropped.
    pub fn is_current(&self, request: u64) -> bool {
        request == self.request
    }

    /// Takes the answer to `request`: the previews to fetch, none when the
    /// request is no longer the latest or it failed.
    pub fn answered(
        &mut self,
        request: u64,
        found: Result<Vec<GifHit>, SearchError>,
    ) -> Vec<String> {
        if !self.is_current(request) {
            return Vec::new();
        }
        match found {
            Ok(hits) => {
                self.state = SearchState::Done;
                self.tiles = hits
                    .into_iter()
                    .map(|hit| GifTile {
                        hit,
                        picture: None,
                        picture_failed: false,
                    })
                    .collect();
                self.tiles.iter().map(|t| t.hit.preview.clone()).collect()
            }
            Err(SearchError::RateLimited) => {
                self.state = SearchState::RateLimited;
                Vec::new()
            }
            Err(SearchError::Unavailable(_)) => {
                self.state = SearchState::Failed;
                Vec::new()
            }
        }
    }

    /// Takes the preview at `preview` for `request`'s tiles: whether
    /// anything shown changed.
    pub fn pictured(&mut self, request: u64, preview: &str, picture: Option<Picture>) -> bool {
        if !self.is_current(request) {
            return false;
        }
        let picture = picture.map(Arc::new);
        let mut changed = false;
        for tile in self.tiles.iter_mut().filter(|t| t.hit.preview == preview) {
            tile.picture_failed = picture.is_none();
            tile.picture = picture.clone();
            changed = true;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_drop_blanks_and_lone_letters() {
        assert_eq!(normalize_query("  "), None);
        assert_eq!(normalize_query("a"), None);
        assert_eq!(normalize_query(" Z "), None);
        assert_eq!(normalize_query("ok"), Some("ok".into()));
        assert_eq!(normalize_query("🔥"), Some("🔥".into()));
        assert_eq!(normalize_query("7"), Some("7".into()));
        assert_eq!(normalize_query(&"x".repeat(300)).unwrap().len(), QUERY_MOST);
        assert_eq!(effective_query(""), "gm");
        assert_eq!(effective_query(" cats "), "cats");
    }

    #[test]
    fn only_gifs_nostr_build_is_shown() {
        assert!(is_gifs_media("https://gifs.nostr.build/a.gif"));
        assert!(!is_gifs_media("https://gifs.nostr.build/"));
        assert!(!is_gifs_media("http://gifs.nostr.build/a.gif"));
        assert!(!is_gifs_media(
            "https://gifs.nostr.build.evil.example/a.gif"
        ));
        assert!(!is_gifs_media(
            "https://evil.example/https://gifs.nostr.build/a.gif"
        ));
        assert!(!is_gifs_media("https://gifs.nostr.build/a.gif other"));
    }

    #[test]
    fn answers_keep_gifs_nostr_build_and_pick_a_preview() {
        let body = br#"{"items":[
            {"id":"1","url":"https://gifs.nostr.build/one.gif","title":" gm ",
             "previews":{"medium":{"width":192,"height":192,
                "animated":"https://gifs.nostr.build/anim/192/one.gif",
                "still":"https://gifs.nostr.build/still/192/one.gif"}}},
            {"id":"2","url":"https://elsewhere.example/two.gif","title":"no"},
            {"id":"3","url":"https://gifs.nostr.build/three.webp",
             "previews":{"medium":{"animated":"https://elsewhere.example/x.gif",
                "still":"https://gifs.nostr.build/still/192/three.webp"}}},
            {"id":"4","url":"https://gifs.nostr.build/four.gif"}
        ],"count":4}"#;
        let hits = parse(body).unwrap();
        assert_eq!(
            hits,
            vec![
                GifHit {
                    url: "https://gifs.nostr.build/one.gif".into(),
                    title: "gm".into(),
                    preview: "https://gifs.nostr.build/anim/192/one.gif".into(),
                },
                GifHit {
                    url: "https://gifs.nostr.build/three.webp".into(),
                    title: String::new(),
                    preview: "https://gifs.nostr.build/still/192/three.webp".into(),
                },
                GifHit {
                    url: "https://gifs.nostr.build/four.gif".into(),
                    title: String::new(),
                    preview: "https://gifs.nostr.build/four.gif".into(),
                },
            ]
        );
        assert!(parse(b"not json").is_err());
        assert_eq!(parse(b"{}").unwrap(), Vec::new());
    }

    #[test]
    fn only_the_latest_search_is_shown() {
        let hit = |n: &str| GifHit {
            url: format!("https://gifs.nostr.build/{n}.gif"),
            title: n.into(),
            preview: format!("https://gifs.nostr.build/anim/192/{n}.gif"),
        };
        let mut search = GifSearch::default();
        let first = search.want("gm".into()).unwrap();
        assert_eq!(search.want("gm".into()), None);
        let second = search.want("cats".into()).unwrap();
        assert!(search.answered(first, Ok(vec![hit("old")])).is_empty());
        assert!(search.tiles.is_empty());
        assert_eq!(search.state, SearchState::Searching);

        let previews = search.answered(second, Ok(vec![hit("a"), hit("b")]));
        assert_eq!(previews.len(), 2);
        assert_eq!(search.state, SearchState::Done);
        assert!(!search.pictured(first, &previews[0], None));
        assert!(search.pictured(second, &previews[1], None));
        assert!(search.tiles[1].picture_failed);
        assert!(!search.tiles[0].picture_failed);
    }

    #[test]
    fn a_failed_search_can_be_retried_and_a_rate_limit_waits() {
        let mut search = GifSearch::default();
        let request = search.want("gm".into()).unwrap();
        search.answered(request, Err(SearchError::Unavailable("down".into())));
        assert_eq!(search.state, SearchState::Failed);
        assert_eq!(search.want("gm".into()), None);
        let again = search.retry().unwrap();
        assert_eq!(search.state, SearchState::Searching);
        search.answered(again, Err(SearchError::RateLimited));
        assert_eq!(search.state, SearchState::RateLimited);
        assert_eq!(search.retry(), None);
        assert_eq!(search.want("gm".into()), None);
    }

    /// The live API, as this program is known to it: run with
    /// `cargo test --bin hushroom gif_search -- --ignored`.
    #[test]
    #[ignore = "asks gifs.nostr.build"]
    fn the_live_api_answers_this_program() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let hits = runtime.block_on(search("gm".into())).unwrap();
        assert!(!hits.is_empty());
        assert!(
            hits.iter()
                .all(|h| is_gifs_media(&h.url) && is_gifs_media(&h.preview))
        );
        let picture = runtime.block_on(preview(hits[0].preview.clone())).unwrap();
        assert!(picture.width <= PREVIEW_WIDTH && picture.height <= PREVIEW_HEIGHT);
        eprintln!(
            "{} GIFs; first preview {}x{}, animated: {}",
            hits.len(),
            picture.width,
            picture.height,
            picture.animation.is_some()
        );
    }
}
