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
    /// The search the results are for, once they're a search's.
    fn searched(&self) -> Option<&str> {
        self.results_for.as_ref()?.as_deref()
    }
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

    pub(super) fn gif_categories_came(
        &mut self,
        result: Result<(Vec<GifCategory>, Option<Gif>), String>,
    ) {
        let picker = &mut self.state.gifs;
        picker.home_loading = false;
        match result {
            Ok((categories, preview)) => {
                picker.categories = categories;
                picker.trending_preview = preview;
            }
            Err(error) => picker.home_error = Some(error),
        }
    }

    pub(super) fn gifs_came(&mut self, query: Option<String>, result: Result<Vec<Gif>, String>) {
        let picker = &mut self.state.gifs;
        if picker.results_for.as_ref() != Some(&query) {
            return;
        }
        picker.loading = false;
        match result {
            Ok(gifs) => picker.results = gifs,
            Err(error) => picker.error = Some(error),
        }
    }

    pub(super) fn gif_suggestions_came(&mut self, query: String, terms: Vec<String>) {
        let picker = &mut self.state.gifs;
        if picker.searched() == Some(query.as_str()) {
            picker.suggestions = terms;
        }
    }

    pub(super) fn favorite_gifs_came(
        &mut self,
        result: Result<Vec<FavoriteGif>, String>,
    ) -> Vec<Effect> {
        self.state.gifs.favorites_asked = false;
        match result {
            Ok(mut favorites) => {
                let picker = &mut self.state.gifs;
                picker.favorites_fresh = true;
                let mut starred = false;
                for (gif, add) in std::mem::take(&mut picker.starred) {
                    starred |= star(&mut favorites, &gif, add);
                }
                self.state.favorite_gifs = Some(favorites);
                self.state.favorite_gifs_changed += 1;
                let mut effects: Vec<Effect> = self.prefetch_favorites().into_iter().collect();
                if starred {
                    let favorites = self.state.favorite_gifs.clone().unwrap_or_default();
                    effects.push(Effect::Backend(Command::Discord(
                        DiscordCommand::SetFavoriteGifs(favorites),
                    )));
                }
                effects
            }
            // The stars used meanwhile wait for the next try.
            Err(error) => {
                tracing::warn!(%error, "could not load the favourite GIFs");
                vec![]
            }
        }
    }

    /// Shows the favourites kept on disk, with the stars used since, until
    /// Discord's come.
    pub(super) fn kept_favorite_gifs_came(&mut self, mut favorites: Vec<FavoriteGif>) {
        let picker = &self.state.gifs;
        if picker.favorites_fresh {
            return;
        }
        for (gif, add) in &picker.starred {
            star(&mut favorites, gif, *add);
        }
        self.state.favorite_gifs = Some(favorites);
        self.state.favorite_gifs_changed += 1;
    }

    /// Fetches ahead what's cheap to keep of Discord's list of favourite GIFs,
    /// on Discord's worker, keeping the cache to the list as it does. Nothing
    /// is held: the files go to the disk, and a tile decodes one when it shows
    /// it. The list kept on disk may be out of date, so it doesn't ask.
    fn prefetch_favorites(&self) -> Option<Effect> {
        let mut seen = HashSet::new();
        let urls = self
            .state
            .favorite_gifs
            .as_ref()?
            .iter()
            .filter(|favorite| !favorite.src.is_empty() && seen.insert(favorite.src.as_str()))
            .map(|favorite| favorite.src.clone())
            .collect();
        Some(Effect::Backend(Command::Discord(
            DiscordCommand::PrefetchFavorites(urls),
        )))
    }

    pub(super) fn gif_picture_came(&mut self, url: String, picture: Option<Arc<Picture>>) {
        let Some(asked) = self.state.gifs.pictures.get_mut(&url) else {
            return;
        };
        match (picture, &asked.picture) {
            // A larger picture that didn't come, or one no larger than that
            // shown, as an earlier ask's coming late, leaves it.
            (None, GifPicture::Shown(_)) => {}
            (Some(picture), GifPicture::Shown(shown)) if picture.width <= shown.width => {}
            (picture, _) => {
                asked.picture = picture.map_or(GifPicture::Failed, GifPicture::Shown);
            }
        }
    }
}

/// Adds `gif` to `favorites`, or takes it out; whether that changed them.
fn star(favorites: &mut Vec<FavoriteGif>, gif: &Gif, add: bool) -> bool {
    match (
        favorites
            .iter()
            .position(|favorite| favorite.url == gif.url),
        add,
    ) {
        (None, true) => {
            let added = FavoriteGif::of(gif, favorites);
            favorites.push(added);
            true
        }
        (Some(at), false) => {
            favorites.remove(at);
            true
        }
        _ => false,
    }
}
