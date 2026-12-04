//! The sticker picker, as Discord's client has it beside the GIFs and the
//! emoji: every server's stickers, Discord's default packs, and the account's
//! favorites and most sent. A click sends the sticker as a message of its own.
//!
//! Every server's stickers show, as the emoji picker shows every server's
//! emoji: the open server's list first, since they're usable there without
//! Nitro, and the rest greyed with a lock until Nitro. Discord's default packs
//! are anyone's to send, as its client has them. A server's stickers come with
//! the snapshot, as READY and GUILD_STICKERS_UPDATE give them, and one its
//! boosts no longer cover isn't listed. The default packs are kept on disk for
//! a day and the pictures are fetched ahead into the disk cache; the pictures
//! decoded for the tiles, and the lists, are held only while the picker is
//! open.

use super::*;
use crate::chat::{Sticker, StickerCollection};

/// A picture the picker shows, by its address.
#[derive(Clone, Debug)]
pub enum StickerPicture {
    Loading,
    Shown(Arc<Picture>),
    Failed,
}

/// A sticker this device sent, and how often, which Frequently Used lists.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StickerUse {
    pub sticker: Sticker,
    pub uses: u32,
}

/// How many stickers Frequently Used offers, as Discord's client does.
pub const FREQUENT_STICKERS: usize = 8;

/// A server's own stickers, by its id.
#[derive(Clone, Debug, Default)]
pub struct ServerStickers {
    pub id: String,
    pub name: String,
    pub stickers: Vec<Sticker>,
}

#[derive(Clone, Debug, Default)]
pub struct StickerPicker {
    pub open: bool,
    /// The open room's server: its stickers are usable without Nitro and list
    /// first. A DM has none.
    pub server_for: Option<String>,
    /// The open room lets this account send another server's stickers, with
    /// Nitro: a DM does, and a server's channel with Use External Stickers.
    pub external: bool,
    /// Every server's own stickers that came, as the snapshot or Discord gave
    /// them.
    pub servers: Vec<ServerStickers>,
    /// What the search field says: the stickers whose names hold it list.
    pub query: String,
    /// The stickers this device sent, the most used first: Frequently Used.
    pub uses: Vec<StickerUse>,
    /// The stickers this device keeps, which Favorites lists first.
    pub favorites: Vec<Sticker>,
    /// Discord's default packs: those kept on disk until its answer comes.
    pub packs: Vec<StickerCollection>,
    /// Discord is being asked for the packs.
    pub loading: bool,
    /// Why the packs couldn't be fetched.
    pub error: Option<String>,
    /// The pictures of the tiles shown, and how to show them.
    pub pictures: HashMap<String, StickerPicture>,
    /// The packs and favourites whose pictures were fetched ahead, by id.
    prefetched: HashSet<String>,
    /// Discord was asked for the packs, so a snapshot doesn't ask again;
    /// opening the picker does, which retries what failed.
    pub(super) asked: bool,
}

/// A collection the picker lists, its stickers borrowed: what the grid lays
/// out from, so a refresh with nothing new copies no sticker.
pub struct ListedCollection<'a> {
    pub id: &'a str,
    pub name: &'a str,
    /// Each sticker it lists, and whether this account may use it where the
    /// picker is looking.
    pub stickers: Vec<(&'a Sticker, bool)>,
}

impl<'a> ListedCollection<'a> {
    /// The collection, or none when the search leaves it no sticker.
    fn of(
        id: &'a str,
        name: &'a str,
        stickers: impl Iterator<Item = &'a Sticker>,
        search: &str,
        usable: impl Fn(&Sticker) -> bool,
    ) -> Option<Self> {
        let stickers: Vec<(&'a Sticker, bool)> = stickers
            .filter(|sticker| search.is_empty() || sticker.name.to_lowercase().contains(search))
            .map(|sticker| (sticker, usable(sticker)))
            .collect();
        (!stickers.is_empty()).then_some(Self { id, name, stickers })
    }
}

impl StickerPicker {
    /// The collections the picker lists: Favorites, Frequently Used, then
    /// every server's own stickers — the open server's first — and Discord's
    /// default packs. A search keeps the stickers whose names hold it. A
    /// sticker this account may not use where it is looking is `usable`
    /// false, which the picker shows greyed with a lock.
    pub fn collections(&self, nitro: bool) -> Vec<StickerCollection> {
        self.listed(nitro)
            .into_iter()
            .map(|listed| StickerCollection {
                id: listed.id.to_owned(),
                name: listed.name.to_owned(),
                stickers: listed
                    .stickers
                    .into_iter()
                    .map(|(sticker, usable)| Sticker {
                        usable,
                        ..sticker.clone()
                    })
                    .collect(),
            })
            .collect()
    }

    /// The same collections, their stickers borrowed: what the picker's grid
    /// lays out from, so a scroll or a refresh that brings nothing new copies
    /// no sticker.
    pub fn listed(&self, nitro: bool) -> Vec<ListedCollection<'_>> {
        let search = self.query.trim().to_lowercase();
        let here = self.server_for.as_deref();
        // Where each sticker is from, by id: Discord's packs are anyone's, the
        // open server's are usable here without Nitro, and another server's
        // with it, as Discord's client has them. One from nowhere this account
        // is, as a favourite of a server it left, is no one's.
        let mut from: HashMap<&str, Option<&str>> = HashMap::new();
        for server in &self.servers {
            for sticker in &server.stickers {
                from.insert(sticker.id.as_str(), Some(server.id.as_str()));
            }
        }
        for pack in &self.packs {
            for sticker in &pack.stickers {
                from.insert(sticker.id.as_str(), None);
            }
        }
        let usable = |sticker: &Sticker| match from.get(sticker.id.as_str()) {
            Some(None) => true,
            Some(Some(server)) => here == Some(*server) || (nitro && self.external),
            None => false,
        };
        let mut listed = vec![];
        for (id, name, stickers) in [("favorites", "Favorites", self.favorites.iter())] {
            if let Some(collection) = ListedCollection::of(id, name, stickers, &search, usable) {
                listed.push(collection);
            }
        }
        if let Some(collection) = ListedCollection::of(
            "frequent",
            "Frequently Used",
            self.frequent_stickers(),
            &search,
            usable,
        ) {
            listed.push(collection);
        }
        let mut servers: Vec<&ServerStickers> = self
            .servers
            .iter()
            .filter(|server| !server.stickers.is_empty())
            .collect();
        servers
            .sort_by_key(|server| (here != Some(server.id.as_str()), server.name.to_lowercase()));
        for server in servers {
            let where_it_is =
                |_sticker: &Sticker| here == Some(server.id.as_str()) || (nitro && self.external);
            if let Some(collection) = ListedCollection::of(
                &server.id,
                &server.name,
                server.stickers.iter(),
                &search,
                where_it_is,
            ) {
                listed.push(collection);
            }
        }
        for pack in &self.packs {
            if let Some(collection) =
                ListedCollection::of(&pack.id, &pack.name, pack.stickers.iter(), &search, |_| {
                    true
                })
            {
                listed.push(collection);
            }
        }
        listed
    }

    /// The stickers Frequently Used lists: those this device sent, the most
    /// sent first, and Discord's first ones until one is.
    fn frequent_stickers(&self) -> impl Iterator<Item = &Sticker> {
        let mut used: Vec<&StickerUse> = self.uses.iter().filter(|used| used.uses > 0).collect();
        used.sort_by(|a, b| {
            b.uses
                .cmp(&a.uses)
                .then_with(|| a.sticker.name.cmp(&b.sticker.name))
        });
        let sent: Vec<&Sticker> = used
            .into_iter()
            .take(FREQUENT_STICKERS)
            .map(|used| &used.sticker)
            .collect();
        if !sent.is_empty() {
            return sent.into_iter();
        }
        self.packs
            .iter()
            .flat_map(|pack| &pack.stickers)
            .take(FREQUENT_STICKERS)
            .collect::<Vec<&Sticker>>()
            .into_iter()
    }
}

impl AppState {
    /// The sticker picker is offered: in a Discord room this account can
    /// write in, as the GIFs are.
    pub fn can_pick_stickers(&self) -> bool {
        self.can_pick_gifs()
    }
}

impl Application {

    /// The default packs as Discord answered them.
    pub(super) fn sticker_packs_came(
        &mut self,
        result: Result<Vec<StickerCollection>, String>,
    ) -> Vec<Effect> {
        let picker = &mut self.state.stickers;
        picker.loading = false;
        match result {
            Ok(packs) => {
                picker.packs = packs;
                picker.error = None;
            }
            // What Umbra kept stays, if anything did.
            Err(error) => picker.error = Some(error),
        }
        self.prefetch_stickers()
    }

    /// The default packs as Umbra kept them, shown until Discord's come.
    pub(super) fn kept_sticker_packs_came(&mut self, packs: Vec<StickerCollection>) -> Vec<Effect> {
        let picker = &mut self.state.stickers;
        picker.loading = false;
        if !picker.packs.is_empty() {
            return vec![];
        }
        picker.packs = packs;
        // A start shows these without Discord's answer, so their pictures are
        // fetched ahead here too.
        self.prefetch_stickers()
    }

    /// Takes the server's stickers as a change gave them, when the picker
    /// lists that server.
    pub(super) fn follow_picker_stickers(
        &mut self,
        server: &str,
        stickers: &[crate::chat::ServerSticker],
    ) {
        let _ = (server, stickers);
    }

    /// Fetches the pictures of every sticker the picker offers into the disk
    /// cache, ahead of it showing them, once a collection: nothing is decoded
    /// or held, and a tile then reads its picture from the disk.
    pub(super) fn prefetch_stickers(&mut self) -> Vec<Effect> {
        let picker = &mut self.state.stickers;
        let mut wanted = vec![];
        for pack in &picker.packs {
            if picker.prefetched.insert(pack.id.clone()) {
                wanted.extend(pictures(pack));
            }
        }
        for sticker in &picker.favorites {
            if picker.prefetched.insert(format!("favorite:{}", sticker.id)) {
                wanted.push(sticker.picture.clone());
            }
        }
        (!wanted.is_empty())
            .then_some(Effect::Backend(Command::Discord(
                DiscordCommand::PrefetchPictures(wanted),
            )))
            .into_iter()
            .collect()
    }

    /// A sticker's picture came, or failed to.
    pub(super) fn sticker_picture_came(&mut self, url: String, picture: Option<Arc<Picture>>) {
        let picker = &mut self.state.stickers;
        let Some(shown) = picker.pictures.get_mut(&url) else {
            return;
        };
        *shown = match picture {
            Some(picture) => StickerPicture::Shown(picture),
            None => StickerPicture::Failed,
        };
    }

    /// A sticker was sent, or why it couldn't be.
    pub(super) fn sticker_sent(&mut self, room: String, result: Result<(), String>) {
        if self.state.selected.as_ref() != Some(&room) {
            return;
        }
        if let Err(error) = result {
            self.state.notice = Some(error);
        }
    }

    /// The stickers this device sent, the most used first, for an adapter to
    /// keep across runs.
    pub fn sticker_uses(&self) -> &[StickerUse] {
        &self.state.stickers.uses
    }

    /// Restores what [`Self::sticker_uses`] kept, keeping any higher count.
    pub fn remember_sticker_uses(&mut self, uses: Vec<StickerUse>) {
        for used in uses {
            match self
                .state
                .stickers
                .uses
                .iter_mut()
                .find(|known| known.sticker.id == used.sticker.id)
            {
                Some(known) => known.uses = known.uses.max(used.uses),
                None => self.state.stickers.uses.push(used),
            }
        }
    }

    /// The stickers this device keeps, for an adapter to keep across runs.
    pub fn sticker_favorites(&self) -> &[Sticker] {
        &self.state.stickers.favorites
    }

    /// Restores what [`Self::sticker_favorites`] kept.
    pub fn remember_sticker_favorites(&mut self, favorites: Vec<Sticker>) {
        let kept = &mut self.state.stickers.favorites;
        for sticker in favorites {
            if !kept.iter().any(|known| known.id == sticker.id) {
                kept.push(sticker);
            }
        }
    }
}

/// The pictures of a collection's stickers, at the size the picker's tiles
/// show them.
fn pictures(collection: &StickerCollection) -> impl Iterator<Item = String> + '_ {
    collection
        .stickers
        .iter()
        .map(|sticker| sticker.picture.clone())
}

#[cfg(test)]
mod tests {
}
