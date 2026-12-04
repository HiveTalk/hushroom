//! The GIF picker, as Discord's client has it beside the emoji: a home of
//! trending terms, a search, the trending GIFs and the account's favourites.
//! A click sends a GIF's page as a message; Shift puts it in the composer.
//! The picker keeps pictures only for the GIFs on screen, or about to be,
//! and none once it closes. A picture whose tile grows, as the picker widens,
//! is fetched again larger, the smaller one showing until it comes.

use super::*;
use crate::chat::{FavoriteGif, Gif, GifCategory};

/// What the picker shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GifView {
    /// The Favorites tile, "Trending GIFs" and the trending terms.
    #[default]
    Home,
    Trending,
    Favorites,
    /// What the search field finds.
    Search,
}

/// A picture the picker shows, by its address.
#[derive(Clone, Debug)]
pub enum GifPicture {
    Loading,
    Shown(Arc<Picture>),
    Failed,
}

/// A picture the picker shows, and the size it was last asked for at.
#[derive(Clone, Debug)]
pub struct AskedPicture {
    pub picture: GifPicture,
    size: (u32, u32),
}

impl AskedPicture {
}

#[derive(Clone, Debug, Default)]
pub struct GifPicker {
    pub open: bool,
    pub view: GifView,
    /// The search field: a search, or in Favorites a filter. It stays as it
    /// was when the picker opens again, as Discord's does.
    pub query: String,
    /// The home's trending terms, kept once they came, and a GIF for its
    /// "Trending GIFs" tile.
    pub categories: Vec<GifCategory>,
    pub trending_preview: Option<Gif>,
    pub home_loading: bool,
    pub home_error: Option<String>,
    /// The GIFs found: a search's, or those trending.
    pub results: Vec<Gif>,
    /// What they're for: a search, or `None` for those trending; `None`
    /// outside while nothing was asked.
    results_for: Option<Option<String>>,
    pub loading: bool,
    pub error: Option<String>,
    /// Terms to try instead, for the search shown.
    pub suggestions: Vec<String>,
    suggested: Option<String>,
    pub pictures: HashMap<String, AskedPicture>,
    /// The favourites were asked for, and those shown are Discord's rather
    /// than those kept on disk.
    favorites_asked: bool,
    favorites_fresh: bool,
    /// Stars used before Discord's favourites came, each adding a GIF or
    /// taking one out: they show at once and reach Discord's once they come,
    /// so a change made elsewhere meanwhile stays.
    starred: Vec<(Gif, bool)>,
}

impl GifPicker {
}

impl AppState {
    /// The favourites the picker lists: the newest first, those whose page
    /// has the filter's letters when there is one, as Discord's client
    /// filters them.
    pub fn shown_favorite_gifs(&self) -> Vec<&FavoriteGif> {
        let squash = |text: &str| -> String {
            text.chars()
                .filter(|c| !matches!(c, '-' | '_' | ' '))
                .flat_map(char::to_lowercase)
                .collect()
        };
        let filter = squash(&self.gifs.query);
        let mut favorites: Vec<&FavoriteGif> = self
            .favorite_gifs
            .iter()
            .flatten()
            .filter(|favorite| filter.is_empty() || squash(&favorite.url).contains(&filter))
            .collect();
        favorites.sort_by_key(|favorite| std::cmp::Reverse(favorite.order));
        favorites
    }

    pub fn is_favorite_gif(&self, url: &str) -> bool {
        self.favorite_gifs
            .iter()
            .flatten()
            .any(|favorite| favorite.url == url)
    }

    /// The GIF picker is offered: in a Discord room this account can write in.
    pub fn can_pick_gifs(&self) -> bool {
        !self.preview
            && self.selected.as_deref().is_some_and(|room| {
                Network::of(room) == Network::Discord && self.can_write_in(room)
            })
    }
}

impl Application {

}

