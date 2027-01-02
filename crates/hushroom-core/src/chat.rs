//! The desktop owns presentation; this task owns the account and voice.
//! The account's network, Cordn, runs in its own module beside this one,
//! `cordn_chat`. This module hands the UI's commands to it and to the call.
use std::{collections::HashMap, num::NonZeroU64, path::PathBuf, sync::Arc};

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::{
    network::{Capabilities, Network},
    voice,
};

/// The text limit Hushroom enforces before queueing a message or an edit.
pub const MAX_MESSAGE_BYTES: usize = 16_000;
pub const PREVIEW_WIDTH: u32 = 550;
pub const PREVIEW_HEIGHT: u32 = 400;
/// Inline expressions are never shown anywhere near attachment size; decoding
/// them at their real order of magnitude is what keeps animated ones small.
pub const EXPRESSION_PREVIEW_WIDTH: u32 = 160;
pub const EXPRESSION_PREVIEW_HEIGHT: u32 = 160;
/// The pictures a pinned message's or a search result's card shows at
/// most; it names the rest.
pub const FOUND_PICTURES: usize = 4;
/// The image viewer shows pictures up to this size, so a full-size photo
/// costs at most about 9 MiB while it's open.
pub const VIEW_WIDTH: u32 = 1920;
pub const VIEW_HEIGHT: u32 = 1200;
/// Keep untrusted SVG parsing and rasterization bounded.
const SVG_MAX_BYTES: usize = 8 * 1024 * 1024;
const SVG_MAX_SIDE: u32 = 4096;
/// The longest side the viewer decodes a picture again at when it is zoomed
/// past its viewing size, held only while that picture is in front.
pub const SHARP_VIEW_MOST: u32 = 4096;
/// The most pixels of that copy: a 4:3 photo at 4096, 48 MiB, held once in
/// memory and once on the GPU. A squarer one is decoded a little smaller.
pub const SHARP_VIEW_PIXELS: u64 = 4096 * 3072;

/// Only Discord says what people are doing.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Activity {}
pub type Activities = Arc<[Activity]>;

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ChatRoom {
    pub id: String,
    /// The network it's on, which its id names too.
    pub network: Network,
    /// What its network lets Hushroom do here.
    pub capabilities: Capabilities,
    pub name: String,
    pub direct: bool,
    pub voice: bool,
    pub encrypted: bool,
    pub members: u64,
    pub unread: u64,
    pub mentions: u64,
    /// Muted in the network's notification settings: a Discord DM.
    pub muted: bool,
    /// When a mute for a while ends, in Unix seconds; none when not muted,
    /// or muted until turned back on. A Cordn chat's, as the sidebar's
    /// hover hint says it.
    pub muted_until: Option<u64>,
    /// The timeline item of the last message this account read here, which
    /// may not be loaded: a Discord `d:` item, ordered by its snowflake, or
    /// a Matrix `e:` event from its read receipt.
    pub last_read: Option<String>,
    /// Listed, but this account may not read it, such as a Discord channel
    /// its roles keep it out of.
    pub locked: bool,
    /// A voice channel this account may not join, which Discord lists with
    /// a lock; its chat may still be readable.
    pub join_locked: bool,
    /// Readable, but this account may not send here, such as a Discord
    /// announcement channel.
    pub read_only: bool,
    /// What reacting this account may do here, which a Discord channel
    /// decides apart from sending: a read-only channel may still take
    /// reactions.
    pub reacts: Reacts,
    /// A Discord channel or thread whose slowmode this account waits out
    /// between messages.
    pub slowed: bool,
    /// When this account's timeout in the room's Discord server ends, in
    /// Unix milliseconds, while it lasts.
    pub timed_out_until: Option<u64>,
    /// The Discord category the channel is listed under, or for a message
    /// request "Message requests" or "Spam"; empty for none.
    pub category: String,
    /// The room id of that Discord category, which tells it from others of
    /// the same name; shared by its channels.
    pub category_id: Option<Arc<str>>,
    /// A Discord message request: readable, but answered by accepting or
    /// ignoring it before replying.
    pub request: bool,
    /// The other person in a one-to-one DM: their Discord user id or Matrix ID.
    pub person: Option<String>,
    /// Who is in a Discord voice channel or DM call, known without joining it.
    pub people: Vec<VoicePerson>,
    /// Whom a Discord DM call here is ringing, other than this account.
    pub ringing: Vec<VoicePerson>,
    /// A Discord DM call here is ringing this account.
    pub incoming: bool,
    /// The address of a Discord DM's picture: the other person's avatar or
    /// the group's icon. See [`Command::Pictures`].
    pub avatar: Option<String>,
    /// The address of the decoration the other person in a one-to-one DM
    /// wears around their avatar, their nameplate, and how they draw their
    /// name.
    pub decoration: Option<Arc<str>>,
    pub nameplate: Option<Arc<Nameplate>>,
    pub style: Option<Arc<NameStyle>>,
    /// The largest file a message here may carry, in bytes.
    pub upload_limit: u64,
    /// A one-to-one Discord DM's other person: whether they're around, when
    /// Discord says, and their custom status or what they're doing.
    pub presence: Option<Presence>,
    pub activity: Option<String>,
    /// What they're doing, in full, as their profile shows it.
    pub activities: Activities,
    /// A Discord thread's channel, by room id: the thread lists under it.
    pub parent: Option<String>,
    /// A Discord forum, whose posts show in place of messages.
    pub forum: bool,
    /// What a Discord channel's icon shows besides.
    pub mark: ChannelMark,
    /// A Discord server's text channel its channel list leaves out unless
    /// it's open or mentions this account, as Discord's client does with
    /// Show All Channels off for one this account doesn't follow; or a
    /// thread of one.
    pub unlisted: bool,
    /// The server tag the other person in a one-to-one DM wears by their
    /// name, as the DM list shows it.
    pub tag: Option<ServerTag>,
    /// The other person is Discord's official account, which the DM list marks.
    pub official: bool,
    /// A one-to-one DM with no messages yet, where the DM list offers to wave.
    pub empty: bool,
    /// A Discord message request's latest message, when it's known.
    pub preview: Option<Box<RequestPreview>>,
    /// When the session of a Discord voice channel with people in it
    /// started, in Unix seconds, as Discord says; its row counts from it.
    pub voice_started: Option<u64>,
    /// When its newest shown message was sent, or it was made when it has
    /// none, in Unix seconds: what a list of chats orders by. 0 when unknown.
    pub last_active: u64,
    /// Its newest shown message, as one line under its name in a list of
    /// chats.
    pub last_message: Option<Arc<str>>,
}

impl ChatRoom {
    /// Whether unread messages count toward badges and the inbox. A muted
    /// room's ordinary unreads stay quiet, but one with a mention still shows.
    pub fn unread_badge(&self) -> bool {
        self.unread > 0 && (!self.muted || self.mention_badge())
    }

    /// Whether mention counts toward badges and the inbox. Muting a direct
    /// conversation quiets it entirely, as Discord's muted DMs are.
    pub fn mention_badge(&self) -> bool {
        self.mentions > 0 && !(self.direct && self.muted)
    }

    /// It has messages: every room but a voice room that has no chat beside
    /// its call.
    pub fn has_text(&self) -> bool {
        !self.voice || self.capabilities.call_beside_chat
    }

    /// A voice channel with a chat beside its call that this account may
    /// read.
    pub fn voice_chat(&self) -> bool {
        self.voice && self.has_text() && !self.locked
    }

    /// A call here is end-to-end encrypted when the room is.
    pub fn call_encrypted(&self) -> bool {
        self.encrypted
    }
}

/// What reacting an account may do in a room, as Discord's client works it
/// out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Reacts {
    /// None, as while timed out, or in an archived thread it may not open
    /// again.
    None,
    /// Only add to a reaction someone added already, or take its own back,
    /// as a Discord channel allows without Add Reactions.
    Existing,
    /// Add any reaction too.
    Any,
}

/// What a Discord channel's icon shows besides its being text, voice, a
/// forum or a thread, as Discord's client draws it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ChannelMark {
    pub kind: MarkKind,
    /// @everyone may not see it, or may not connect to a voice channel,
    /// which a lock on the icon shows.
    pub private: bool,
    /// Age-restricted, which a warning sign on the icon shows.
    pub age_restricted: bool,
}

/// The kinds of Discord channel with an icon of their own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MarkKind {
    #[default]
    Plain,
    Announcement,
    /// A media channel, a forum of pictures and videos.
    Media,
    Stage,
    /// The server's rules channel, whatever its kind.
    Rules,
}

/// A Discord message request's latest message, as the requests list shows it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RequestPreview {
    /// Plain text on one line, or what files it carries.
    pub text: String,
    /// When it came, in Unix milliseconds.
    pub at: u64,
}

/// The most files one message carries, as Discord allows.
pub const MAX_FILES: usize = 10;

/// The game the Discord account shows it plays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Playing {
    pub name: String,
    /// When it started, in Unix milliseconds, when the game says.
    pub started_ms: Option<u64>,
}

/// A file waiting in the composer to go with the next message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Staged {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    /// A picture the composer can preview.
    pub image: bool,
    /// Covered until clicked, where the room's network has spoilers.
    pub spoiler: bool,
    /// Sent as an inline/shrunk custom emoji or small GIF (`emoji-media` + `:shortcode:`)
    /// rather than a full-size attachment (`imeta`).
    pub shrink_inline: bool,
    /// The file's own caption, as typed. The file [`draft_caption_index`]
    /// names doesn't use it: the draft is its caption.
    pub caption: String,
}

/// Which staged file the composer's draft captions: the first sent as a file
/// of its own, as cordn.net has it. A file shrunk inline is part of the text,
/// not a message of its own, so it has no caption.
pub fn draft_caption_index(staged: &[Staged]) -> Option<usize> {
    staged.iter().position(|file| !file.shrink_inline)
}

impl Staged {
    /// The file at `path`, if it's one a message here may carry: at most
    /// `limit` bytes.
    pub fn read(path: PathBuf, limit: u64) -> Result<Self, String> {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let metadata = std::fs::metadata(&path)
            .ok()
            .filter(std::fs::Metadata::is_file)
            .ok_or_else(|| format!("Hushroom could not read {name}."))?;
        if metadata.len() > limit {
            return Err(format!(
                "{name} is {}; files here can be up to {}.",
                file_size(metadata.len()),
                file_size(limit)
            ));
        }
        let image = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                ["png", "jpg", "jpeg", "gif", "webp", "svg"]
                    .contains(&extension.to_lowercase().as_str())
            });
        Ok(Self {
            path,
            name,
            size: metadata.len(),
            image,
            spoiler: false,
            shrink_inline: false,
            caption: String::new(),
        })
    }
}

/// Why files dropped on the window can't go with the next message, in the
/// words of Discord's client, which refuses such a drop whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Something other than files, such as a folder.
    Invalid,
    /// With the files already waiting, more than [`MAX_FILES`].
    TooMany,
    /// One is larger than the conversation's limit, in bytes.
    TooLarge(u64),
}

impl Refusal {
    /// Why files dropped with `staged` waiting and a limit of `limit` bytes
    /// each can't go, if they can't.
    pub fn of(paths: &[PathBuf], staged: usize, limit: u64) -> Option<Self> {
        if paths.is_empty() || !paths.iter().all(|path| path.is_file()) {
            return Some(Self::Invalid);
        }
        if staged + paths.len() > MAX_FILES {
            return Some(Self::TooMany);
        }
        paths
            .iter()
            .any(|path| std::fs::metadata(path).is_ok_and(|metadata| metadata.len() > limit))
            .then_some(Self::TooLarge(limit))
    }

    pub fn title(&self) -> &'static str {
        match self {
            Self::Invalid => "Invalid file type",
            Self::TooMany => "Too many uploads!",
            Self::TooLarge(_) => "Your files are too powerful",
        }
    }

    pub fn help(&self) -> String {
        match self {
            Self::Invalid => "That file type is not supported.".into(),
            Self::TooMany => format!("You can only upload {MAX_FILES} files at a time!"),
            // As Discord's client writes sizes here, to two places.
            Self::TooLarge(limit) => format!(
                "Max file size is {:.2} MB please.",
                *limit as f64 / 1_048_576.
            ),
        }
    }
}

/// A file going with a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutgoingFile {
    pub path: PathBuf,
    /// Marked as a spoiler, which only Discord keeps.
    pub spoiler: bool,
    /// Sent as an inline/shrunk custom emoji or small GIF (`emoji-media` + `:shortcode:`)
    /// rather than a full-size attachment (`imeta`).
    pub shrink_inline: bool,
    /// The file's own caption, as the network writes it, sent with it. Empty
    /// for the first full-size file, which the message's text captions.
    pub caption: String,
}

impl From<PathBuf> for OutgoingFile {
    fn from(path: PathBuf) -> Self {
        Self {
            path,
            spoiler: false,
            shrink_inline: false,
            caption: String::new(),
        }
    }
}

/// The caption each full-size file of a message goes with, in order, where
/// each file is a message of its own (one `imeta` each), as cordn.net sends
/// them. The first carries the message's text, with the custom emoji it
/// names, unless the file has a caption of its own; every other file carries
/// its own caption.
pub fn file_captions(body: &str, files: &[OutgoingFile]) -> Vec<String> {
    files
        .iter()
        .enumerate()
        .map(|(index, file)| {
            if index == 0 && file.caption.is_empty() {
                body.to_owned()
            } else {
                file.caption.clone()
            }
        })
        .collect()
}

/// Whether a message's text needs a message of its own, besides its files':
/// when there is text and no full-size file carries it.
pub fn text_goes_apart(body: &str, files: &[OutgoingFile]) -> bool {
    let carried = files.first().is_some_and(|file| file.caption.is_empty());
    !carried && !body.trim().is_empty()
}

/// A file size as people read it: bytes, KB, then MB.
pub fn file_size(bytes: u64) -> String {
    match bytes {
        0..1_024 => format!("{bytes} B"),
        1_024..1_048_576 => format!("{:.0} KB", bytes as f64 / 1_024.),
        _ => {
            let megabytes = bytes as f64 / 1_048_576.;
            if megabytes.fract() == 0.0 {
                format!("{megabytes:.0} MB")
            } else {
                format!("{megabytes:.1} MB")
            }
        }
    }
}

/// Makes `list` share `items`, keeping what it held at each place where the
/// item there is the same one, or equal to it. Returns whether it changed.
pub fn sync_list<'a, T: PartialEq + 'a>(
    list: &mut Vec<Arc<T>>,
    items: impl IntoIterator<Item = &'a Arc<T>>,
) -> bool {
    sync_with(
        list,
        items,
        |held, item| Arc::ptr_eq(held, item) || **held == ***item,
        Arc::clone,
    )
}

/// [`sync_list`] for items made afresh: the list keeps what it held where
/// that's equal to the new item, so whoever shares it goes on sharing it.
pub fn share_list<T: PartialEq>(
    list: &mut Vec<Arc<T>>,
    items: impl IntoIterator<Item = T>,
) -> bool {
    sync_with(list, items, |held, item| **held == *item, Arc::new)
}

fn sync_with<T, I>(
    list: &mut Vec<Arc<T>>,
    items: impl IntoIterator<Item = I>,
    same: impl Fn(&Arc<T>, &I) -> bool,
    share: impl Fn(I) -> Arc<T>,
) -> bool {
    let mut changed = false;
    let mut count = 0;
    for item in items {
        match list.get_mut(count) {
            Some(held) if same(held, &item) => {}
            Some(held) => {
                *held = share(item);
                changed = true;
            }
            None => {
                list.push(share(item));
                changed = true;
            }
        }
        count += 1;
    }
    changed |= list.len() > count;
    list.truncate(count);
    // Growing a room at a time can leave room for twice as many.
    if list.capacity() > count + count / 4 {
        list.shrink_to_fit();
    }
    changed
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct VoicePerson {
    pub id: String,
    pub name: String,
    /// The address of their avatar; see [`Command::Pictures`].
    pub avatar: Option<String>,
    /// Muted or deafened, by themselves or by a Discord server.
    pub muted: bool,
    pub deafened: bool,
    /// Muted or deafened by the Discord server, which shows in red.
    pub server_muted: bool,
    pub server_deafened: bool,
    /// Sharing their screen.
    pub streaming: bool,
    /// Their camera is on.
    pub video: bool,
    /// This account, in the call on another client, as Discord shows it:
    /// dimmed, without its icons.
    pub elsewhere: bool,
}

#[derive(Clone, Default, PartialEq, Eq, Hash)]
pub struct ChatServer {
    pub id: String,
    pub name: String,
    pub channels: Vec<String>,
    /// A Discord server, reached through the linked Discord account.
    pub discord: bool,
    /// Its unread messages don't mark it in the rail; mentions still do.
    pub muted: bool,
    /// Out of reach in a Discord outage, shown as last known until it's back.
    pub unavailable: bool,
    /// The address of the server's icon; see [`Command::Pictures`].
    pub icon: Option<String>,
    /// The tag its members can wear, if it offers one.
    pub tag: Option<ServerTag>,
    /// The folder it sits in on the rail. A folder's servers come one after
    /// another in [`RoomIndex::servers`].
    pub folder: Option<ServerFolder>,
    /// Its muted channels stay out of the channel list, as this account's
    /// Discord notification settings for it say.
    pub hide_muted: bool,
    /// A Discord Community server, whose channel list opens Browse
    /// Channels.
    pub community: bool,
    /// The room ids of the channels this account pinned to the top of its
    /// channel list, a Discord server's, in the order they show there.
    pub pinned: Vec<String>,
    /// The address of its banner, which tops its channel list.
    pub banner: Option<String>,
    /// Verified or partnered, which its name carries a tick for.
    pub verified: bool,
    /// Its scheduled events that haven't ended, soonest first, which its
    /// channel list counts in an "N Events" row.
    pub events: Vec<ServerEvent>,
    /// How many boosts it has, when its owner shows the boost progress bar
    /// above its channels.
    pub boosts: Option<u32>,
}

/// A Discord server's scheduled event, as its events list shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct ServerEvent {
    pub id: String,
    pub name: String,
    /// When it starts, in seconds since the epoch.
    pub start: i64,
    /// Where it is, if it says.
    pub location: Option<String>,
    /// Under way now.
    pub active: bool,
    pub interested: u64,
}

/// Which messages notify, in a Discord server or channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyLevel {
    All,
    Mentions,
    Nothing,
}

/// How a Discord server, channel or category notifies this account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Notifications {
    /// Muted itself, at least till `muted_until`. A channel in a muted
    /// category shows muted too ([`ChatRoom::muted`]), but isn't itself.
    pub muted: bool,
    /// When the mute ends, in Unix milliseconds; none while it lasts until
    /// unmuted.
    pub muted_until: Option<u64>,
    /// Its own level; none to follow its category, or for a server, the
    /// server's default.
    pub level: Option<NotifyLevel>,
    /// The level that applies when `level` is none, as a menu's subtitle
    /// shows it.
    pub inherited: NotifyLevel,
}

/// What a Discord channel is: a text or voice channel, or a category.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChannelKind {
    #[default]
    Text,
    Voice,
    Category,
}

/// What a Discord channel's dialog sets: its name, and for a text channel
/// its topic, how many seconds its slowmode makes each person wait between
/// messages, and whether it's age-restricted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChannelSettings {
    pub name: String,
    pub topic: String,
    pub slowmode: u32,
    pub nsfw: bool,
}

/// A folder of servers on the rail, as Discord's server list keeps them.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ServerFolder {
    /// Unique across networks, such as `discord-folder:7`.
    pub id: String,
    /// Its name; none when it has none, and the rail names it by its servers.
    pub name: Option<String>,
    /// Its colour as RGB; none for the default.
    pub color: Option<u32>,
}

/// A room's standing from its power levels: Matrix's admin is 100 and moderator 50.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    Admin,
    Moderator,
    Member,
}

/// The server tag a Discord user wears beside their name: a few letters
/// from a server they represent, with that server's badge.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ServerTag {
    pub text: Arc<str>,
    /// The address of the badge's picture; see [`Command::Pictures`].
    pub badge: Option<Arc<str>>,
    /// The Discord server it's from, by its guild id, whose card it opens;
    /// none when that isn't known.
    pub guild: Option<NonZeroU64>,
}

/// A nameplate someone equips from Discord's shop: a strip of picture behind
/// their row in a member list or their account card, in a palette's colour.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Nameplate {
    /// The address of its picture; see [`Command::Pictures`].
    pub picture: Arc<str>,
    /// The RGB colours its gradient takes from its palette, on a dark theme
    /// and on a light one; none leaves the picture bare.
    pub colors: Option<[u32; 2]>,
}

/// A Discord display name style: how someone's name is drawn, with up to
/// five colours. See `hushroom_discord::collectibles::Style` for the ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NameStyle {
    pub font: u8,
    pub effect: u8,
    len: u8,
    colors: [u32; 5],
}

impl NameStyle {
    /// A style with up to five of `colors`.
    pub fn new(font: u8, effect: u8, colors: &[u32]) -> Self {
        let len = colors.len().min(5);
        let mut kept = [0; 5];
        kept[..len].copy_from_slice(&colors[..len]);
        Self {
            font,
            effect,
            len: len as u8,
            colors: kept,
        }
    }

    /// The RGB colours it asks for.
    pub fn colors(&self) -> &[u32] {
        &self.colors[..usize::from(self.len)]
    }
}

/// One layer of a profile effect: an animated picture laid over a profile
/// card at a place, shown from a time for a duration, and again after a delay
/// when it loops. Times are milliseconds after the card opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectLayer {
    /// The address of its picture; see [`Command::Pictures`].
    pub src: String,
    pub x: i32,
    pub y: i32,
    pub start: u32,
    pub duration: u32,
    pub looped: bool,
    pub loop_delay: u32,
}

/// A Discord profile effect, which plays over a profile card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileEffect {
    /// The SKU a profile names it by.
    pub sku: String,
    /// The picture that shows while it doesn't play.
    pub still: Option<String>,
    /// Its layers, the lowest first.
    pub layers: Vec<EffectLayer>,
}

impl ProfileEffect {
    /// The addresses of its pictures.
    pub fn pictures(&self) -> impl Iterator<Item = &str> {
        self.still
            .as_deref()
            .into_iter()
            .chain(self.layers.iter().map(|layer| layer.src.as_str()))
    }
}

/// Whether a picture is a layer of a profile frame,
/// `/collectibles-shop/{sku}/{id}/static`, where a decoration's or
/// nameplate's still is `/collectibles-shop/{sku}/static`.
pub fn is_frame_layer(url: &str) -> bool {
    url.split_once("/collectibles-shop/")
        .is_some_and(|(_, rest)| rest.ends_with("/static") && rest.matches('/').count() == 2)
}

/// The address of a banner's moving version: Discord's moving pictures have
/// hashes that start with `a_`, and come as GIFs.
pub fn moving_banner(url: &str) -> Option<String> {
    let (start, end) = url.split_once(".png?")?;
    let hash = start.rsplit('/').next()?;
    hash.starts_with("a_").then(|| format!("{start}.gif?{end}"))
}

/// Marks the address of a profile effect's picture, which decodes at the
/// card's size rather than an avatar's.
pub const EFFECT_PICTURE: &str = "#effect";

/// A person's profile, as their profile card shows it. Matrix gives what the
/// member list knows; Discord adds the rest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profile {
    /// Their Discord user id or Matrix ID, as in [`ChatMember::id`].
    pub id: String,
    pub name: String,
    /// Their Discord username or Matrix ID.
    pub handle: String,
    /// The address of their avatar; see [`Command::Pictures`].
    pub avatar: Option<String>,
    /// The address of the decoration they wear around it.
    pub decoration: Option<Arc<str>>,
    /// How they draw their name.
    pub style: Option<Arc<NameStyle>>,
    /// The SKU of the profile effect they equip, which
    /// [`Event::ProfileEffect`] describes.
    pub effect: Option<String>,
    /// The layers of the frame around their card, the back ones first; none
    /// without one, or until [`Event::ProfileFrame`] says what it is.
    pub frame: Arc<[ProfileFrameLayer]>,
    /// The two colours of their profile's theme, when they set one.
    pub theme: Option<[u32; 2]>,
    /// The address of their banner, and its colour when there's no picture.
    pub banner: Option<String>,
    pub accent: Option<u32>,
    pub pronouns: String,
    /// Their "About me", as Markdown.
    pub bio: String,
    /// The address their Nostr profile says they are (NIP-05), such as
    /// `alice@example.com`.
    pub nip05: Option<String>,
    pub presence: Option<Presence>,
    pub activity: Option<String>,
    pub activities: Activities,
    /// Their roles, highest first: Discord roles in this server, or Matrix
    /// room roles above member.
    pub roles: Vec<ProfileRole>,
    /// When they made their Discord account, as a date.
    pub created: Option<String>,
    /// When they joined this server, as a date.
    pub joined: Option<String>,
    /// The server `joined` is of, whose icon shows beside it: its name and
    /// the address of its icon.
    pub server_name: String,
    pub server_icon: Option<String>,
    /// The servers and friends this account shares with them.
    pub servers: Vec<ProfileServer>,
    pub friends: Vec<ProfileFriend>,
    /// The server tag they wear by their name, on Discord.
    pub tag: Option<ServerTag>,
    /// The badges their Discord profile shows, in Discord's order.
    pub badges: Vec<ProfileBadge>,
    /// The custom emoji in their bio, which show as their pictures once
    /// those arrive; the bio names each as `:name:`.
    pub bio_emoji: Vec<CustomEmoji>,
    /// The note this account keeps on them, as the full profile edits it.
    pub note: String,
    /// The accounts on other services their profile shows.
    pub connections: Vec<ProfileConnection>,
    /// The widgets on their Discord board.
    pub widgets: Vec<ProfileWidget>,
    /// Where their Discord wishlist is, if they have one that's said.
    pub wishlist_place: Option<WishlistPlace>,
    /// Their Discord wishlist, as far as it's been asked for.
    pub wishlist: Wishlist,
    /// Their board's games and applications were asked after, and came.
    pub board_asked: bool,
    pub board_named: bool,
    /// What they did lately, once asked for.
    pub recent: Vec<RecentActivity>,
    pub recent_asked: bool,
    /// Discord's answer to it came, even an empty or failed one.
    pub recent_came: bool,
}

/// The rooms of `groups`, each a room id and its members' keys, that have
/// `person` among their members. Keys match in either case.
pub fn rooms_with_member<M: AsRef<str>>(
    person: &str,
    groups: impl IntoIterator<Item = (String, Vec<M>)>,
) -> Vec<String> {
    groups
        .into_iter()
        .filter(|(_, members)| {
            members
                .iter()
                .any(|m| m.as_ref().eq_ignore_ascii_case(person))
        })
        .map(|(room, _)| room)
        .collect()
}

/// One picture of a profile frame; see `hushroom_discord::profile::FrameLayer`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileFrameLayer {
    pub src: String,
    pub kind: String,
    pub anchor: String,
    pub front: bool,
}

/// A past thing on someone's Activity tab.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecentActivity {
    pub title: String,
    pub subtitle: String,
    pub picture: Option<String>,
    pub music: bool,
    /// When it ended, in Unix milliseconds.
    pub at: Option<u64>,
}

/// A widget on a Discord board.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileWidget {
    pub title: String,
    /// The application it shows, whose name is its title once it's asked.
    pub application: Option<String>,
    pub games: Vec<ProfileGame>,
    /// It lists games, rather than something shown only in Discord.
    pub lists_games: bool,
}

/// A game on a widget.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileGame {
    pub id: String,
    pub name: String,
    /// The address of its picture.
    pub icon: Option<String>,
    /// What they said about it.
    pub comment: Option<String>,
}

/// Where a Discord wishlist is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WishlistPlace {
    pub id: String,
    /// Only its owner may see it.
    pub private: bool,
}

/// An item on a Discord wishlist.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WishlistItem {
    pub name: String,
    /// The address of its picture, for those that have one.
    pub picture: Option<String>,
}

/// A Discord wishlist, as far as Hushroom has asked for it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Wishlist {
    /// Nobody opened it yet.
    #[default]
    Unasked,
    /// Discord is being asked.
    Loading,
    Loaded(Vec<WishlistItem>),
    /// Discord won't show it to this account.
    Hidden,
    /// Discord didn't answer or wasn't understood.
    Failed,
}

/// An account on another service on a profile, such as Steam.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileConnection {
    /// The service: `steam`, `twitch`, `github`.
    pub kind: String,
    pub name: String,
    pub verified: bool,
    /// Where the account is, when it can be opened.
    pub url: Option<String>,
    /// When the account was made, as a date, when the service says.
    pub since: Option<String>,
}

/// A badge on a profile, such as HypeSquad Bravery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileBadge {
    /// What it says on hover.
    pub description: String,
    /// The address of its picture; see [`Command::Pictures`].
    pub icon: String,
    /// Where a click on it goes, when it goes anywhere.
    pub link: Option<String>,
    /// What its tooltip shows when it levels up.
    pub level: Option<ProfileBadgeLevel>,
}

/// The level a badge has reached, as its tooltip shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileBadgeLevel {
    /// The kind of badge, above the level's name.
    pub kind: Option<String>,
    /// The level's name.
    pub title: String,
    /// How far along they are.
    pub progress: String,
    /// The address of the large picture of the level.
    pub picture: String,
}

/// A server a profile's person shares with this account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileServer {
    /// As in [`ChatServer::id`].
    pub id: String,
    pub name: String,
    /// The addresses of its icon and banner; see [`Command::Pictures`].
    pub icon: Option<String>,
    pub banner: Option<String>,
    /// How many members it has, when known, and channels this account sees.
    pub members: Option<u64>,
    pub channels: usize,
    /// The person's nickname there, when they set one.
    pub nick: Option<String>,
}

/// A friend a profile's person shares with this account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileFriend {
    /// Their Discord user id.
    pub id: String,
    pub name: String,
    /// The address of their avatar; see [`Command::Pictures`].
    pub avatar: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileRole {
    pub name: String,
    /// Its RGB colour, for a coloured Discord role.
    pub color: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatMember {
    pub id: String,
    /// A Discord application's account, which the list marks APP.
    pub bot: bool,
    /// The display name, or the user ID without one, as on the member's messages.
    pub name: String,
    /// Their Discord username, such as `ann`.
    pub username: Option<String>,
    pub role: Role,
    /// The address of their avatar; see [`Command::Pictures`].
    pub avatar: Option<String>,
    /// The address of the decoration they wear around it, and their
    /// nameplate, which a member list draws behind their row.
    pub decoration: Option<Arc<str>>,
    pub nameplate: Option<Nameplate>,
    /// How they draw their name.
    pub style: Option<Arc<NameStyle>>,
    /// The heading Discord lists them under, with its size, such as
    /// `Online — 12`. Matrix members are grouped by `role` instead.
    pub group: Option<String>,
    /// The address of the picture of the role their group is, and of the
    /// highest of their roles that has one, which a member list draws by
    /// the group's heading and by their name.
    pub group_icon: Option<Arc<str>>,
    pub role_icon: Option<Arc<str>>,
    /// Whether they're around; Matrix members have no presence here.
    pub presence: Option<Presence>,
    /// The RGB colour of their name, from their highest coloured Discord role.
    pub color: Option<u32>,
    /// Their custom status, else what they're doing, from Discord, and
    /// what they're doing in full.
    pub activity: Option<String>,
    pub activities: Activities,
    /// Their roles' ids, as far as they're known, shared with what learned
    /// them.
    pub roles: Arc<[String]>,
    /// When their Discord timeout ends, in Unix milliseconds, while they're
    /// timed out as far as Hushroom knows.
    pub timed_out_until: Option<u64>,
    /// The server tag they wear by their name, on Discord.
    pub tag: Option<ServerTag>,
    /// Since when they've boosted the Discord server, in Unix milliseconds,
    /// while they do.
    pub boosting_since: Option<u64>,
}

/// Someone to start a DM with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contact {
    /// Their Discord or Matrix user id.
    pub id: String,
    pub name: String,
    /// The address of their avatar; see [`Command::Pictures`].
    pub avatar: Option<String>,
    /// Who they are to this account, such as "Discord friend", or their Matrix id.
    pub detail: String,
    pub discord: bool,
}

/// Whether a Discord member is around, as their status dot shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Presence {
    Online,
    /// Online, and only on a phone.
    Mobile,
    Idle,
    DoNotDisturb,
    Offline,
}

pub struct RoomIndex {
    pub rooms: Vec<ChatRoom>,
    pub servers: Vec<ChatServer>,
}

/// Where a message is in the SDK's persistent send queue.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Delivery {
    #[default]
    Sent,
    Sending,
    /// A connection problem paused the queue; Hushroom sends it when the connection returns.
    Waiting,
    /// The server refused it; it stays until the user retries or cancels it.
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub author: String,
    /// The address of the author's avatar, where the network gives one; see
    /// [`Command::Pictures`].
    pub avatar: Option<String>,
    pub body: String,
    /// The original message's item, to jump to it; none when it's gone.
    pub item: Option<String>,
    /// The author's role colour, where the network gives one.
    pub color: Option<u32>,
}

/// Who used which Discord app command a message answers, as the line
/// above it says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsedCommand {
    /// Who used it, by name in the conversation, and Matrix-style user id,
    /// which opens their card.
    pub user: String,
    pub sender: String,
    /// The address of their avatar; see [`Command::Pictures`].
    pub avatar: Option<String>,
    /// Their role colour, where the network gives one.
    pub color: Option<u32>,
    /// The command as the line names it: `/name sub` for a slash command,
    /// its name for one used from a person's or message's menu.
    pub name: String,
    /// A slash command, which clicking puts in the composer for its picker
    /// to find: its name without the `/` or its subcommands.
    pub slash: Option<String>,
    /// The person a command from their menu was used on, by name.
    pub target: Option<String>,
}

/// A Discord thread a message leads to: the one started from it, or that
/// its notice names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadLink {
    /// The thread's room id, which [`crate::application::Action::Open`] opens.
    pub room: String,
    pub name: String,
    /// Its messages after the first, when Hushroom knows.
    pub messages: Option<u64>,
    pub archived: bool,
}

/// A Discord custom emoji, which shows as `text` until its picture arrives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomEmoji {
    /// Its name between colons, such as `:pog:`, as message bodies and
    /// reaction keys show it.
    pub text: String,
    pub id: String,
    pub animated: bool,
    /// Whether this account may use it in the room it is looking at: Nitro
    /// reaches every server's, and animated ones; without it, only the room's
    /// own server's still ones. The emoji picker shows the others greyed, as
    /// Discord's does.
    pub usable: bool,
    /// The address of its picture; see [`Command::Pictures`].
    pub picture: String,
}

/// A message a search found, and the room it's in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchHit {
    pub room: String,
    pub message: ChatMessage,
}

/// The size custom emoji pictures are downloaded at: enough for text's emoji on
/// a doubled display, and for a message of nothing but emoji.
pub const EMOJI_PICTURE_SIZE: u32 = 64;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reaction {
    pub key: String,
    pub count: usize,
    pub mine: bool,
    pub authors: Vec<String>,
}

/// Someone who reacted to a message, as a list of them shows them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reactor {
    /// Their user id.
    pub id: String,
    /// Their name where the message is.
    pub name: String,
    /// Their username, or Matrix id; empty when it's their name.
    pub username: String,
    /// Their avatar's address; empty for none.
    pub avatar: String,
    /// It's this account.
    pub me: bool,
}

/// A decoded, size-limited preview. Hushroom never hands undecoded media to the UI.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// The picture, or an animation's first frame.
    pub rgba: Pixels,
    /// What moves; none for a still.
    pub animation: Option<Animation>,
}

/// A picture's RGBA pixels. Once the UI has said how to make its own buffers
/// ([`set_pixel_buffers`]), they're made in one, which it shows without a
/// copy; until then, and without a UI, they're a plain vector.
pub struct Pixels(Box<dyn PixelBuffer>);

/// Memory a picture's RGBA pixels live in.
pub trait PixelBuffer: std::any::Any + Send + Sync {
    fn bytes(&self) -> &[u8];
}

impl PixelBuffer for Vec<u8> {
    fn bytes(&self) -> &[u8] {
        self
    }
}

/// Makes a buffer for a `width` by `height` picture holding `rgba`.
pub type MakePixels = fn(u32, u32, &[u8]) -> Box<dyn PixelBuffer>;

static MAKE_PIXELS: std::sync::OnceLock<MakePixels> = std::sync::OnceLock::new();

/// Makes every picture's pixels with `make` from now on.
pub fn set_pixel_buffers(make: MakePixels) {
    let _ = MAKE_PIXELS.set(make);
}

/// Makes a buffer the UI draws from as it is, taking `rgba` without a copy:
/// see [`set_shown_pixels`].
pub type MakeShownPixels = fn(u32, u32, Vec<u8>) -> Box<dyn PixelBuffer>;

static MAKE_SHOWN_PIXELS: std::sync::OnceLock<MakeShownPixels> = std::sync::OnceLock::new();

/// Makes the pixels of a picture decoded only to be shown
/// ([`decode_shown_picture`]) with `make`, on the thread that decodes it.
/// `make` may put them in its own order, so such a picture's bytes are for
/// the UI that made them; without it they stay RGBA.
pub fn set_shown_pixels(make: MakeShownPixels) {
    let _ = MAKE_SHOWN_PIXELS.set(make);
}

impl Pixels {
    /// Pixels for [`decode_shown_picture`]: see [`set_shown_pixels`].
    fn shown(width: u32, height: u32, rgba: Vec<u8>) -> Self {
        match MAKE_SHOWN_PIXELS.get() {
            Some(make) => Self(make(width, height, rgba)),
            None => Self(Box::new(rgba)),
        }
    }

    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Self {
        match MAKE_PIXELS.get() {
            Some(make) => Self(make(width, height, &rgba)),
            None => Self(Box::new(rgba)),
        }
    }

    /// The buffer the pixels are in, when it's a `T`.
    pub fn buffer<T: PixelBuffer>(&self) -> Option<&T> {
        (self.0.as_ref() as &dyn std::any::Any).downcast_ref()
    }
}

impl Default for Pixels {
    fn default() -> Self {
        Self(Box::new(Vec::new()))
    }
}

impl std::ops::Deref for Pixels {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        self.0.bytes()
    }
}

impl std::fmt::Debug for Pixels {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Pixels({} bytes)", self.len())
    }
}

impl PartialEq for Pixels {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl Eq for Pixels {}

/// An animation, kept as its file and decoded a frame at a time as it shows:
/// decoded whole, a few seconds of a GIF take tens of megabytes.
#[derive(Debug, PartialEq, Eq)]
pub struct Animation {
    /// How long each frame shows, in milliseconds.
    pub delays: Vec<u32>,
    /// How many times its file says it plays, before holding its last frame;
    /// 0 for ever.
    pub plays: u32,
    file: AnimationFile,
    format: AnimationFormat,
}

/// Where an animation's file is: in memory, or on disk, where Hushroom keeps
/// the pictures it downloaded, and where it takes no memory.
#[derive(Debug, PartialEq, Eq)]
enum AnimationFile {
    Memory(Arc<[u8]>),
    Disk(PathBuf),
}

/// Where an animation's file is kept, other than in a copy of its own.
#[derive(Clone, Copy)]
enum Kept<'a> {
    /// Nowhere: the picture keeps a copy.
    Nowhere,
    /// In this file on disk.
    File(&'a std::path::Path),
}

impl AnimationFile {
    /// Where `data` is kept, or a copy of it.
    fn of(data: &[u8], kept: Kept<'_>) -> Self {
        match kept {
            Kept::Nowhere => Self::Memory(Arc::from(data)),
            Kept::File(file) => Self::Disk(file.to_owned()),
        }
    }

    fn open(&self) -> Option<AnimationReader> {
        match self {
            Self::Memory(data) => Some(AnimationReader::Memory(std::io::Cursor::new(data.clone()))),
            Self::Disk(path) => std::fs::File::open(path)
                .inspect_err(|error| tracing::debug!(%error, "could not read an animation"))
                .ok()
                .map(|file| AnimationReader::Disk(std::io::BufReader::new(file))),
        }
    }
}

/// An animation's file, read from the start.
pub(crate) enum AnimationReader {
    Memory(std::io::Cursor<Arc<[u8]>>),
    Disk(std::io::BufReader<std::fs::File>),
}

impl std::io::Read for AnimationReader {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Memory(reader) => reader.read(buffer),
            Self::Disk(reader) => reader.read(buffer),
        }
    }
}

impl std::io::BufRead for AnimationReader {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        match self {
            Self::Memory(reader) => reader.fill_buf(),
            Self::Disk(reader) => reader.fill_buf(),
        }
    }

    fn consume(&mut self, amount: usize) {
        match self {
            Self::Memory(reader) => reader.consume(amount),
            Self::Disk(reader) => reader.consume(amount),
        }
    }
}

impl std::io::Seek for AnimationReader {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        match self {
            Self::Memory(reader) => reader.seek(to),
            Self::Disk(reader) => reader.seek(to),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AnimationFormat {
    Gif,
    Png,
    WebP,
}

impl Picture {
    /// About how much memory the picture holds: its pixels, and an
    /// animation's file when that is in memory rather than on disk.
    pub fn heap_bytes(&self) -> usize {
        let file = match &self.animation {
            Some(Animation {
                file: AnimationFile::Memory(data),
                ..
            }) => data.len(),
            _ => 0,
        };
        self.rgba.len().saturating_add(file)
    }

    /// An animation's frames from the first, as RGBA at the picture's size,
    /// each decoded as it's taken; none for a still.
    pub fn frames(&self) -> Box<dyn Iterator<Item = Vec<u8>>> {
        let Some(animation) = &self.animation else {
            return Box::new(std::iter::empty());
        };
        let (width, height) = (self.width, self.height);
        let Some(file) = animation.file.open() else {
            return Box::new(std::iter::empty());
        };
        let frames: Box<dyn Iterator<Item = Vec<u8>>> = match animation.format {
            format => match image_frames(file, format) {
                Some((_, frames)) => Box::new(
                    frames
                        .map_while(Result::ok)
                        .map(move |frame| shrink(frame.into_buffer(), width, height)),
                ),
                None => Box::new(std::iter::empty()),
            },
        };
        Box::new(frames.take(animation.delays.len()))
    }

}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attachment {
    pub name: String,
    pub size: Option<u64>,
    pub image: bool,
    /// The full image's width and height, when the sender said.
    pub dimensions: Option<(u32, u32)>,
    pub preview: Option<Arc<Picture>>,
    /// The preview could not be downloaded or decoded; the file can still be saved.
    pub preview_failed: bool,
    pub placement: Placement,
    /// Marked as a spoiler: its picture is covered until clicked.
    pub spoiler: bool,
    /// A video that plays in place of its picture, which is its poster:
    /// [`Command::PlayVideo`].
    pub video: bool,
    /// A GIF that can be a favourite: a linked one, or an attached `.gif`.
    pub gif: Option<Gif>,
    /// Its address on the web, which Copy Link and Open Link give, and from
    /// which [`Command::CopyAttachment`] copies its picture. Only Discord's
    /// attachments have one.
    pub url: Option<Arc<str>>,
    /// Its alt text, which a screen reader reads in place of the picture.
    pub description: Option<String>,
}

/// What [`Command::Video`] tells the video playing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VideoCommand {
    /// Play, from the start once it ended.
    Play,
    Pause,
    /// Move to this many milliseconds in.
    Seek(u64),
    /// Draw it to fit this many pixels, as when the window grows.
    Size {
        width: u32,
        height: u32,
    },
    Mute(bool),
    /// Play it this loud, from 0 to 1 as the slider stands, unmuted; 0
    /// mutes it, keeping the level it had.
    Volume(f32),
    Stop,
}

/// The video playing in the conversation view.
#[derive(Clone, Debug)]
pub struct Video {
    pub room: String,
    pub item: String,
    /// Its attachment's index in the item's attachments.
    pub index: usize,
    /// Its pictures, while it plays.
    pub frames: Option<Arc<crate::frames::Frames>>,
    /// How long it plays, once the file says.
    pub duration_ms: Option<u64>,
    /// Its pictures' full width and height, once its file opens.
    pub size: Option<(u32, u32)>,
    /// Until its file opens.
    pub loading: bool,
    pub playing: bool,
    /// It played to its end.
    pub ended: bool,
    /// It has sound that plays.
    pub sound: bool,
    pub muted: bool,
    /// How loud it plays unmuted, from 0 to 1 as the slider stands.
    pub volume: f32,
    /// Why it stopped, for the person.
    pub error: Option<String>,
}

/// A voice message's recording as its sender's client described it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VoiceMessage {
    /// How long it plays, in milliseconds.
    pub duration_ms: u64,
    /// How loud it is along its length, from 0 to 255.
    pub waveform: Arc<[u8]>,
}

/// The voice message playing, or paused, in the conversation view.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VoicePlayback {
    pub room: String,
    pub item: String,
    /// Until its file downloads.
    pub loading: bool,
    pub playing: bool,
    /// How far it has played, in milliseconds.
    pub position_ms: u64,
    /// Why it stopped, for the person.
    pub error: Option<String>,
}

/// How fast and loud voice messages play, as the person last chose while
/// Hushroom runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoiceTuning {
    /// 1, 1.5 or 2 times as fast, at the same pitch.
    pub speed: f32,
    /// From 0 to 1 as the slider stands, kept while muted.
    pub volume: f32,
    pub muted: bool,
}

impl Default for VoiceTuning {
    fn default() -> Self {
        Self {
            speed: 1.0,
            volume: 1.0,
            muted: false,
        }
    }
}

/// Where an attachment's picture shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Placement {
    /// With the message's files and images.
    #[default]
    Message,
    /// Large, in the message's embed at this index.
    Embed(usize),
    /// Small, beside the text of the embed at this index.
    Thumbnail(usize),
    /// On its own, without a frame: a Discord sticker.
    Sticker,
    /// In the Discord component row with this slot: [`CardRow::Media`], or
    /// beside a section's text, [`Beside::Thumbnail`].
    Component(usize),
    /// The recording of the message's [`VoiceMessage`], which plays from its
    /// waveform rather than showing as a file.
    Voice,
}

/// A Discord link preview or bot card. Empty texts are left out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Embed {
    /// The RGB colour of the bar down its side.
    pub color: Option<u32>,
    /// The site, such as "YouTube".
    pub provider: String,
    pub author: String,
    pub title: String,
    /// Where the title leads.
    pub url: String,
    /// Markdown.
    pub description: String,
    pub fields: Vec<EmbedField>,
    pub footer: String,
    /// Its large picture is a video's poster, which opens `url`.
    pub video: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmbedField {
    pub name: String,
    /// Markdown.
    pub value: String,
    /// Shares a row with the inline fields beside it.
    pub inline: bool,
}

/// A Discord message's container of components, or a run of components
/// outside one, which shows without a frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Card {
    pub framed: bool,
    /// The RGB colour of a container's accent bar.
    pub color: Option<u32>,
    pub rows: Vec<CardRow>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CardRow {
    /// Markdown, and what a section shows beside it.
    Text {
        text: String,
        beside: Option<Beside>,
    },
    /// The attachments placed [`Placement::Component`] with this slot: a
    /// gallery's pictures, or a file.
    Media(usize),
    /// A gap, and with `divider` a line across it.
    Separator {
        divider: bool,
        large: bool,
    },
    Buttons(Vec<CardButton>),
    /// A menu, by what it shows before it's opened.
    Select {
        text: String,
        disabled: bool,
        kind: u64,
        custom_id: String,
        options: Vec<CardOption>,
        defaults: Vec<String>,
        channel_types: Vec<u64>,
        min_values: u64,
        max_values: u64,
    },
    /// Components of a kind Hushroom can't show.
    Unknown,
}

/// What a section shows beside its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Beside {
    /// The picture placed [`Placement::Component`] with this slot.
    Thumbnail(usize),
    Button(CardButton),
}

/// An app's button. Only a link's does anything in Hushroom: the others
/// would ask the app, which Hushroom can't yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardButton {
    /// Its emoji, a custom one by `:name:`, then its label.
    pub label: String,
    pub style: ButtonStyle,
    /// Where a link button leads.
    pub url: Option<String>,
    /// What its app knows it by, when using it asks the app.
    pub custom_id: Option<String>,
    /// What a premium button offers in its app's store.
    pub sku_id: Option<String>,
    pub disabled: bool,
}

/// An option of a select menu in an app's message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardOption {
    pub label: String,
    pub value: String,
    pub description: Option<String>,
    pub default: bool,
    /// Shown before its label: the emoji itself, or a custom one by
    /// `:name:`.
    pub emoji: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonStyle {
    Primary,
    Secondary,
    Success,
    Danger,
    Link,
    Premium,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatMessage {
    /// Stable row key across the local echo and its remote event.
    pub id: String,
    /// The timeline item that actions apply to: `e:` event ID or `t:` transaction ID.
    pub item: String,
    /// The Discord app that owns interactive components, when one is known.
    pub application_id: Option<String>,
    /// The Discord interaction it answers, by its id.
    pub interaction: Option<String>,
    /// The command whose answer it is, which shows above it as Discord's
    /// "{user} used /{name}", when it doesn't quote a message instead.
    pub used: Option<UsedCommand>,
    pub flags: u64,
    pub author: String,
    /// The author's Matrix user ID, which tells apart people sharing a display name.
    pub sender: String,
    /// Its text hides what's between `||` until clicked, as Discord's does.
    pub spoilers: bool,
    /// The address of the author's avatar; see [`Command::Pictures`].
    pub avatar: Option<String>,
    /// The address of the decoration the author wears around it, and how
    /// they draw their name.
    pub decoration: Option<Arc<str>>,
    pub style: Option<Arc<NameStyle>>,
    /// The RGB colour of the author's name, from their highest coloured
    /// Discord role.
    pub color: Option<u32>,
    /// The author is a Discord bot or webhook.
    pub bot: bool,
    /// The server tag the author wears by their name, on Discord.
    pub tag: Option<ServerTag>,
    /// Forwarded on Discord: its body, files and embeds are the original's.
    pub forwarded: bool,
    pub body: String,
    /// The body is Markdown source whose sender also sent formatting.
    pub formatted: bool,
    pub time: String,
    /// Seconds since the Unix epoch; zero when unknown.
    pub timestamp: u64,
    pub own: bool,
    pub edited: bool,
    pub deleted: bool,
    /// Mentions this account or a group it's in, other than as a reply to
    /// its message. The timeline highlights it.
    pub mentions_me: bool,
    /// Replies to this account's message, which the timeline highlights
    /// while it's new; see [`Self::highlighted`].
    pub replies_to_me: bool,
    pub delivery: Delivery,
    pub reply: Option<Reply>,
    pub reactions: Vec<Reaction>,
    /// Files and images, in the order the sender attached them, then the
    /// pictures of `embeds`. Matrix messages carry at most one.
    pub attachments: Vec<Attachment>,
    pub embeds: Vec<Embed>,
    /// A Discord app's buttons and menus, or for a message made of
    /// components, all it shows.
    pub cards: Vec<Card>,
    /// Who and what the body mentions, which it links to.
    pub mentions: Vec<crate::mention::Mentioned>,
    /// The Discord custom emoji its body and reactions show.
    pub emoji: Vec<CustomEmoji>,
    /// Decoded Cordn custom emojis, stickers, and shrunk inline GIFs keyed by `shortcode` (without colons).
    pub inline_emojis: Vec<(String, Arc<Picture>)>,
    /// The attachments, by index, whose picture is not fetched until their
    /// Load button is pressed: [`MediaPrivacy::auto_load`].
    pub held_media: Vec<usize>,
    pub can_reply: bool,
    pub can_edit: bool,
    pub can_delete: bool,
    pub can_react: bool,
    /// A sent message whose content can be sent again to another conversation.
    pub can_forward: bool,
    /// Among its conversation's pinned messages.
    pub pinned: bool,
    /// This account may pin it, or unpin it: [`Command::Pin`].
    pub can_pin: bool,
    /// The Discord thread it started, or that it tells of.
    pub thread: Option<ThreadLink>,
    /// The Discord poll it asks.
    pub poll: Option<Poll>,
    /// The calendar event it posts, as that event stands now.
    pub event: Option<Arc<crate::calendar_event::CalendarEvent>>,
    /// NIP-64 (`kind: 64`) Chess game PGN envelope carried inside Cordn MLS.
    pub chess: Option<ChessNip64>,
    /// A Discord voice message's recording, its first attachment, which
    /// plays in place of a file card: [`Command::PlayVoiceMessage`].
    pub voice: Option<VoiceMessage>,
    /// What it tells of, when it's a notice in place of a message, such as
    /// Discord's that someone pinned one; its body says it after its
    /// author's name.
    pub notice: Option<Notice>,
}

/// A notice in place of a message, as Discord's client marks it: with an
/// icon, its author's name, and what it tells of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub kind: NoticeKind,
    /// What follows the author's name, such as "joined the server."
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoticeKind {
    /// Its author pinned a message, by item, which it links to.
    Pinned(Option<String>),
    Joined,
    ThreadStarted,
    Call,
    PollResult,
    /// Something at this point of the conversation could not be read on
    /// this device. It has no author.
    SyncIssue,
}

/// A NIP-64 (`kind: 64`) Chess game PGN envelope carried inside Cordn MLS.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChessNip64 {
    pub pgn: String,
    pub alt: Option<String>,
    pub game_id: Option<String>,
    pub wire_json: Option<String>,
}

/// A Discord poll as a message shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Poll {
    pub question: String,
    pub answers: Vec<PollAnswer>,
    /// When it closes, in seconds since the Unix epoch.
    pub expiry: Option<u64>,
    /// It takes votes no more: Discord counted them for the last time.
    pub finalized: bool,
    /// One may pick several answers.
    pub multiselect: bool,
    /// This account may close it now: its author.
    pub can_end: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PollAnswer {
    pub id: u64,
    pub text: String,
    /// Its emoji, as a reaction's key: the emoji itself, or `:name:` for a
    /// custom one, among the message's [`ChatMessage::emoji`].
    pub emoji: Option<String>,
    pub votes: usize,
    pub mine: bool,
}

/// A Discord poll to post.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewPoll {
    pub question: String,
    pub answers: Vec<NewPollAnswer>,
    /// How long it takes votes, in hours.
    pub hours: u32,
    pub multiselect: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewPollAnswer {
    pub text: String,
    /// The emoji itself, or a custom one's `name:id`, as a reaction takes it.
    pub emoji: Option<String>,
}

impl Poll {
    /// Whether it takes votes no more at `now`, in seconds since the Unix epoch.
    pub fn closed(&self, now: u64) -> bool {
        self.finalized || self.expiry.is_some_and(|expiry| expiry <= now)
    }

    /// This account voted.
    pub fn voted(&self) -> bool {
        self.answers.iter().any(|answer| answer.mine)
    }
}

impl ChatMessage {
    /// Whether the timeline highlights it: a mention always, as Discord's
    /// client does, and a reply to this account's message while it's `new`.
    pub fn highlighted(&self, new: bool) -> bool {
        self.mentions_me || (self.replies_to_me && new)
    }

    /// The files its More menu offers to save, as [`Command::SaveAttachment`]'s
    /// index into `attachments` and the item's label: every picture, video,
    /// voice note and file, including those shown in an embed's card, unless
    /// it was deleted. One file is "Download"; several are each named, and a
    /// name given twice is numbered so the items differ.
    pub fn downloads(&self) -> Vec<(usize, String)> {
        if self.deleted {
            return Vec::new();
        }
        if let [_] = self.attachments.as_slice() {
            return vec![(0, "Download".to_owned())];
        }
        let mut seen: HashMap<&str, usize> = HashMap::new();
        self.attachments
            .iter()
            .enumerate()
            .map(|(index, attachment)| {
                let count = seen.entry(attachment.name.as_str()).or_default();
                *count += 1;
                let label = if *count == 1 {
                    format!("Download {}", attachment.name)
                } else {
                    format!("Download {} ({count})", attachment.name)
                };
                (index, label)
            })
            .collect()
    }
}

/// Where a timeline's new messages start: the index of the first after
/// `seen`, the message last read when it opened or its newest then. It's
/// past the end while `seen` isn't known, or the timeline doesn't have it.
pub fn first_new(messages: &[Arc<ChatMessage>], seen: Option<&str>) -> usize {
    let Some(seen) = seen else {
        return messages.len();
    };
    messages
        .iter()
        .position(|message| message.item == seen)
        .map_or(messages.len(), |at| at + 1)
}

static NO_EMBEDDED_NOTES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether a Nostr note a message links to shows as a card, looked up on
/// relays, as a backend starts. It builds timelines as it signs in, before
/// it reads its first command, so the saved choice is set here first;
/// [`Command::EmbeddedNotes`] changes it afterwards.
pub fn set_starting_embedded_notes(shown: bool) {
    NO_EMBEDDED_NOTES.store(!shown, std::sync::atomic::Ordering::Relaxed);
}

/// See [`set_starting_embedded_notes`].
pub fn starting_embedded_notes() -> bool {
    !NO_EMBEDDED_NOTES.load(std::sync::atomic::Ordering::Relaxed)
}

static LAST_MESSAGES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the room list carries each chat's newest message, as a backend
/// starts: only a list that shows it asks for it, since reading it costs a
/// look at each group. [`Command::LastMessages`] changes it afterwards.
pub fn set_starting_last_messages(wanted: bool) {
    LAST_MESSAGES.store(wanted, std::sync::atomic::Ordering::Relaxed);
}

/// See [`set_starting_last_messages`].
pub fn starting_last_messages() -> bool {
    LAST_MESSAGES.load(std::sync::atomic::Ordering::Relaxed)
}

/// How loading history ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum History {
    /// It's in the timeline. With `start` the room's first message is
    /// loaded, so there's nothing before it; with `present` its newest is,
    /// so the timeline follows live messages. Without `present` it's a
    /// window of older messages, which live ones don't go in.
    Loaded { start: bool, present: bool },
    /// It failed, and [`Event::RoomError`] said why.
    Failed,
}

/// Which history a page loaded; see [`Event::HistoryLoaded`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// [`Command::Earlier`].
    Earlier,
    /// [`Command::Later`].
    Later,
    /// [`Command::Around`].
    Around,
    /// The newest page of a room, as it opens or loads again: what shows of
    /// it by then is all there is.
    Latest,
}

#[cfg(feature = "cordn")]
pub use crate::cordn_chat::{
    InviteLinkStyle, new_nostr_connect, restyle_coordinator_link, restyle_group_link, wait_nostr_connect, CordnCommand,
    CordnCoordinator, CordnJoinRequest, CordnProfileCard, CordnRoomDetails, CordnSnapshot, CordnStart,
    CordnWelcome, RelayHealth, RelayState, CoordinatorKeyPackages, KeyPackageView, EventDraft, event_draft, event_draft_changing, default_greeting,
};
/// What the dev-mode panel and the health check show, from the runtime's
/// [`CordnSnapshot`] fields.
#[cfg(feature = "cordn")]
pub use hushroom_cordn::runtime::{MdDevInfo, MdHealth};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Start {
    /// Resume the saved account `pubkey` names, in lowercase hex.
    Restore { pubkey: String },
    #[cfg(feature = "cordn")]
    Cordn(CordnStart),
}

/// What is fetched from other people's servers without being asked for,
/// as Settings → Preferences says. Each such fetch tells the server the
/// person's IP address. Both are on unless turned off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaPrivacy {
    /// Attached pictures and the pictures a message links to come as their
    /// row shows. Off, each waits for its Load button,
    /// [`Command::LoadMedia`], and custom emoji in messages show as their
    /// `:shortcode:`.
    pub auto_load: bool,
    /// Profile pictures, group pictures and banners. Off, initials show.
    pub avatars: bool,
}

impl Default for MediaPrivacy {
    fn default() -> Self {
        Self {
            auto_load: true,
            avatars: true,
        }
    }
}

static HOLD_MEDIA: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static HIDE_AVATARS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The [`MediaPrivacy`] a backend starts with. It fetches as it signs in,
/// before it reads its first command, so the saved choice is set here
/// first; [`Command::MediaPrivacy`] changes it afterwards.
pub fn set_starting_media_privacy(media: MediaPrivacy) {
    use std::sync::atomic::Ordering;
    HOLD_MEDIA.store(!media.auto_load, Ordering::Relaxed);
    HIDE_AVATARS.store(!media.avatars, Ordering::Relaxed);
}

/// See [`set_starting_media_privacy`].
pub fn starting_media_privacy() -> MediaPrivacy {
    use std::sync::atomic::Ordering;
    MediaPrivacy {
        auto_load: !HOLD_MEDIA.load(Ordering::Relaxed),
        avatars: !HIDE_AVATARS.load(Ordering::Relaxed),
    }
}

/// How a message goes, besides what it says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SendOptions {
    /// A reply that doesn't notify the person it replies to.
    pub quiet_reply: bool,
}

/// What the UI asks of the network and voice. [`Command::route`] decides
/// which of them carries out each one.
#[derive(Clone)]
pub enum Command {
    Voice(voice::Command),
    /// Download icons and avatars by address. Each that arrives comes back
    /// as [`Event::Picture`]; one that fails doesn't.
    Pictures(Vec<String>),
    /// Fetch the pictures of custom emoji and GIFs by shortcode, as they
    /// first show: none is fetched before. Each that arrives comes with the
    /// next snapshot.
    Expressions(Vec<String>),
    /// What is fetched without being asked for, from now on.
    MediaPrivacy(MediaPrivacy),
    /// Fetch the picture of one attachment of the open room that waits
    /// for its Load button: [`ChatMessage::held_media`]. It stays loaded.
    LoadMedia {
        item: String,
        index: usize,
    },
    #[cfg(feature = "cordn")]
    Cordn(CordnCommand),
    /// Whether the Nostr notes messages link to show as cards, looked up
    /// on relays, from now on. Off, they stay links and nothing is looked up.
    EmbeddedNotes(bool),
    /// Whether the room list carries each chat's newest message
    /// ([`ChatRoom::last_message`]) from now on.
    LastMessages(bool),
    /// Show a room.
    Open(String),
    /// Close the open room.
    CloseRoom,
    /// Queue a Markdown message, optionally replying to an item, with the
    /// files at `files`.
    Send {
        room: String,
        body: String,
        reply: Option<String>,
        options: SendOptions,
        files: Vec<OutgoingFile>,
    },
    Edit {
        room: String,
        item: String,
        body: String,
    },
    /// Forward an item of the open room to `target`, then send `note` there
    /// as a message of its own, if any.
    Forward {
        room: String,
        item: String,
        target: String,
        note: Option<String>,
    },
    React {
        room: String,
        item: String,
        key: String,
    },
    /// Who reacted to an item with `key`: up to `limit` of them, after the
    /// one with id `after`. [`Event::Reactors`] follows.
    Reactors {
        room: String,
        item: String,
        key: String,
        after: Option<String>,
        limit: u32,
    },
    /// Vote for `answers` of a Discord poll in place of this account's vote;
    /// none takes it back.
    Vote {
        room: String,
        item: String,
        answers: Vec<u64>,
    },
    /// Post a poll in a Discord conversation. [`Event::PollPosted`] follows.
    SendPoll {
        room: String,
        poll: NewPoll,
    },
    /// Close this account's Discord poll now.
    EndPoll {
        room: String,
        item: String,
    },
    /// Who voted for `answer` of a Discord poll, as [`Command::Reactors`]
    /// asks who reacted. [`Event::Reactors`] follows, with the answer's id
    /// as its key.
    Voters {
        room: String,
        item: String,
        answer: u64,
        after: Option<String>,
        limit: u32,
    },
    Delete {
        room: String,
        item: String,
    },
    /// Pin a Discord message to its channel's pinned messages, or unpin it.
    Pin {
        room: String,
        item: String,
        pinned: bool,
    },
    Retry {
        room: String,
        item: String,
    },
    /// Save the attachment at `index` in an item's attachments.
    SaveAttachment {
        room: String,
        item: String,
        index: usize,
        path: PathBuf,
    },
    /// Download the picture of the attachment at `index` in an item's
    /// attachments, for the clipboard; it arrives as [`Event::Copied`].
    CopyAttachment {
        room: String,
        item: String,
        index: usize,
    },
    /// Download an image attachment at viewing size; it arrives as
    /// [`Event::Image`].
    ViewImage {
        room: String,
        item: String,
        index: usize,
    },
    /// Decode an image attachment again with its long side at most `side`
    /// pixels, for the viewer zoomed past its viewing size; it arrives as
    /// [`Event::SharpImage`].
    SharpImage {
        room: String,
        item: String,
        index: usize,
        side: u32,
    },
    /// Play an attachment's video where its poster shows, at most `width`
    /// by `height` pixels, on `speakers`, stopping any other; it goes as
    /// [`Event::Video`].
    PlayVideo {
        room: String,
        item: String,
        index: usize,
        width: u32,
        height: u32,
        speakers: Option<String>,
    },
    /// Control the video playing.
    Video(VideoCommand),
    /// Play a voice message's recording on `speakers`, from where it was
    /// paused, or from the start in place of any other; it goes as
    /// [`Event::VoiceMessage`].
    PlayVoiceMessage {
        room: String,
        item: String,
        speakers: Option<String>,
        tuning: VoiceTuning,
    },
    /// Pause the voice message playing.
    PauseVoiceMessage,
    /// Look for people to start a DM with; the backend answers with
    /// [`Event::People`].
    FindPeople {
        query: String,
    },
    /// This account is typing in a room, or stopped. Backends tell others no more
    /// often than their network expects.
    Typing {
        room: String,
        typing: bool,
    },
    /// Mark a room read up to its newest message.
    MarkRead {
        room: String,
    },
    /// Store a room's composer text in the encrypted session store; empty text clears it.
    SaveDraft {
        room: String,
        body: String,
    },
    /// Load the page of history before the room's oldest loaded message;
    /// [`Event::HistoryLoaded`] follows. A backend loads one page at a time
    /// per room, and answers at once when the first message is loaded.
    Earlier(String),
    /// Load the page after the newest message of a window of older
    /// messages, which [`Command::Around`] opened; [`Event::HistoryLoaded`]
    /// follows, and says when the window reached the newest message.
    Later(String),
    /// Show the messages around an item of the open room in place of its
    /// timeline: a window of older messages, unless it reaches the newest.
    /// [`Event::HistoryLoaded`] answers first; the timeline follows, the
    /// window or, when loading it failed, what was shown. Any page of
    /// history on its way is dropped.
    Around {
        room: String,
        item: String,
    },
    /// Show the room's newest messages again in place of a window of older
    /// ones, reusing those the backend kept where it can.
    Present(String),
    /// The timeline items in or near the viewport. Only their image previews
    /// need decoding; metadata for other loaded items stays available. While
    /// the timeline follows its newest message, `at_end`, a busy one lets go
    /// of its oldest; rows above go without moving it only then.
    VisibleMessages {
        room: String,
        items: Vec<String>,
        at_end: bool,
        /// Last row scrolled past, excluding the list's offscreen overdraw.
        read_through: Option<String>,
    },
    RetrySync,
    Logout,
    /// Stop the account's backend without signing it out: its key packages
    /// stay published and `last-account` still names it, so it can be
    /// resumed or switched back to.
    Park,
}

/// A GIF Discord's picker found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Gif {
    /// The provider's id, which a pick is reported by.
    pub id: Option<String>,
    /// Its page, which a message sends and favourites are kept by.
    pub url: String,
    /// Its picture.
    pub src: String,
    /// The same picture as a `.gif`.
    pub gif_src: String,
    pub width: u32,
    pub height: u32,
}

/// A trending search term in the GIF picker, with a GIF of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GifCategory {
    pub name: String,
    pub src: String,
}

/// A sticker the sticker picker offers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sticker {
    pub id: String,
    pub name: String,
    /// Discord's `format_type`: 1 PNG, 2 APNG, 3 Lottie, 4 GIF.
    pub format: u64,
    /// Its picture's address, at the size the picker's tiles show it.
    pub picture: String,
    /// This account may use it where it is looking: another server's sticker
    /// or Discord's own needs Nitro, which the picker marks with a lock.
    pub usable: bool,
}

/// Stickers the picker lists under one heading: a server's own, or one of
/// Discord's default packs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StickerCollection {
    /// The pack's id, or a server's for its own stickers.
    pub id: String,
    pub name: String,
    pub stickers: Vec<Sticker>,
}

/// A favourite GIF, as Discord's settings keep it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FavoriteGif {
    /// Its page, by which it's kept.
    pub url: String,
    /// The picture shown for it.
    pub src: String,
    /// The picture is a video rather than an image.
    pub video: bool,
    pub width: u32,
    pub height: u32,
    /// When it was added: one more than the newest before it.
    pub order: u32,
}

impl FavoriteGif {
    /// `gif` as a favourite after those `kept`, as Discord's client adds
    /// one: a video keeps its `.gif` instead, which every client shows.
    pub fn of(gif: &Gif, kept: &[Self]) -> Self {
        let video_src = gif.src.ends_with(".mp4") || gif.src.ends_with(".webm");
        let src = if video_src && !gif.gif_src.is_empty() && gif.gif_src != gif.src {
            gif.gif_src.clone()
        } else {
            gif.src.clone()
        };
        let image = [".webp", ".avif", ".gif"]
            .iter()
            .any(|extension| src.ends_with(extension));
        Self {
            url: gif.url.clone(),
            video: !image && video_src,
            src,
            width: gif.width,
            height: gif.height,
            order: kept.iter().map(|kept| kept.order).max().unwrap_or(0) + 1,
        }
    }
}

/// What the card of a Discord server's emoji shows of it beyond the name and
/// icon Hushroom already has, as `GET /guilds/{guild.id}/preview` answers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerPreview {
    /// How many of its members are online, when Discord counts them.
    pub online: Option<u64>,
    /// Discover lists it, as the features it lists say.
    pub discoverable: bool,
}

/// What a server tag's card shows of the server it's from, as `GET
/// /guilds/{guild.id}/profile` answers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TagServer {
    pub name: String,
    /// The address of its icon, when it has one.
    pub icon: Option<String>,
    /// What it says of itself; empty without it.
    pub description: String,
    /// How many members it has, and how many are online, when Discord
    /// counts them.
    pub members: Option<u64>,
    pub online: Option<u64>,
    /// When it was made, from its id, in Unix milliseconds.
    pub created_ms: u64,
}

/// What Discord answered for a server tag's card: the server's profile, none
/// for a server that shows it only to its members, or why it failed.
pub type TagServerAnswer = Result<Option<TagServer>, String>;

/// A page of a Discord server's settings, as its sidebar lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsSection {
    Profile,
    Engagement,
    BoostPerks,
    Emoji,
    Stickers,
    Members,
    Roles,
    Invites,
    Safety,
    AuditLog,
    Bans,
}

/// A page of a Discord server's audit log, as Discord sends it: its
/// entries, newest first, and the names they refer to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuditLog {
    pub entries: Vec<AuditEntry>,
    /// The users the entries name, by id.
    pub users: HashMap<String, AuditUser>,
    /// The names of the webhooks, integrations, threads, events, AutoMod
    /// rules and app commands the entries name, by id.
    pub names: HashMap<String, String>,
}

/// Something done in a Discord server, as its audit log records it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuditEntry {
    /// A snowflake, which holds when.
    pub id: String,
    /// Discord's `action_type`, such as 20 for a kick.
    pub action: u16,
    pub target: Option<String>,
    /// Who did it, by user id.
    pub user: Option<String>,
    pub reason: Option<String>,
    pub changes: Vec<AuditChange>,
    /// What Discord adds for some actions, such as a count or a channel.
    pub options: serde_json::Value,
}

/// A field an entry changed, from and to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuditChange {
    pub key: String,
    pub old: serde_json::Value,
    pub new: serde_json::Value,
}

/// A user an audit log names: their username, as Discord's log shows it,
/// and their avatar's address.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuditUser {
    pub name: String,
    pub avatar: String,
}

/// Someone banned from a Discord server, as Bans lists them: their name,
/// and their username under it once they have a display name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ban {
    pub user: RoleMember,
    /// Why, as the moderator gave it; none from a ban made while Bans was
    /// open, as in Discord's client.
    pub reason: Option<String>,
}

/// A member holding a role, as Manage Members lists them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoleMember {
    pub id: String,
    pub name: String,
    pub username: Option<String>,
    pub avatar: String,
}

/// Who carries out a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    Voice,
    Cordn,
}

impl Command {
    /// Who a command is for: the call, or the account's chat backend.
    pub(crate) fn route(&self) -> Route {
        match self {
            Command::Voice(_) => Route::Voice,
            _ => Route::Cordn,
        }
    }
}

/// What fell short of a forward to one conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForwardFailure {
    /// The message wasn't forwarded there, and why.
    Forward(String),
    /// It was, but the message added to it wasn't sent, and why.
    Note(String),
}

/// A backup file that was written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupFile {
    pub path: PathBuf,
    /// Sealed with a passphrase. Otherwise the file holds the account's
    /// secret key as plain text.
    pub encrypted: bool,
}

pub enum Event {
    Voice(voice::State),
    /// The video [`Command::PlayVideo`] plays, as it changes; none once it stops.
    Video(Option<Video>),
    /// A voice message's playback state, or None when stopped.
    VoiceMessage(Option<VoicePlayback>),
    /// An image [`Command::ViewImage`] asked for, or why it can't show.
    Image {
        room: String,
        item: String,
        index: usize,
        picture: Result<Arc<Picture>, &'static str>,
    },
    /// An image [`Command::SharpImage`] asked for; none when it couldn't be
    /// had, and the viewer keeps the one it shows.
    SharpImage {
        room: String,
        item: String,
        index: usize,
        side: u32,
        picture: Option<Arc<Picture>>,
    },
    /// A new message to notify the person of.
    Notify(Notification),
    /// A calendar event this account means to go to is about to start.
    Remind(Reminder),
    /// A group's events that are not cancelled, past ones too, sent
    /// whenever they may have changed. None when it has none, or is left.
    Calendar {
        room: String,
        events: Vec<crate::calendar_event::Listed>,
    },
    /// People to start a DM with, as [`Command::FindPeople`] found them.
    People {
        query: String,
        people: Vec<Contact>,
    },
    /// The DM that was asked for, by room id, or why it couldn't start.
    DmStarted(Result<String, String>),
    /// Who can be messaged, as [`CordnCommand::KeyPackageDirectory`] and
    /// [`CordnCommand::CheckReachable`] find them on the account's
    /// coordinators. A request is answered more than once: names and
    /// pictures, and the people checked, come in after the listing.
    ///
    /// [`CordnCommand::KeyPackageDirectory`]: crate::cordn_chat::CordnCommand::KeyPackageDirectory
    /// [`CordnCommand::CheckReachable`]: crate::cordn_chat::CordnCommand::CheckReachable
    KeyPackageDirectory(crate::people_directory::DirectoryUpdate),
    /// Whether a member was removed from a group, or why not.
    PersonSaved(Result<(), String>),
    /// A conversation's pinned messages, the latest pinned first, or why
    /// they didn't come.
    Pins {
        room: String,
        result: Result<Vec<ChatMessage>, String>,
    },
    /// What a search of every conversation found: the newest `limit` of the
    /// messages that hold every word of `query` and how many there are in
    /// all, or why the conversations could not be read. `query` and `limit`
    /// are those of the request it answers.
    SearchResults {
        query: String,
        limit: u32,
        result: Result<(Vec<SearchHit>, u32), String>,
    },
    /// The group that people were invited to, by room id, or why they
    /// couldn't be.
    GroupChanged(Result<String, String>),
    /// Whether the backend made, changed or deleted the channel a dialog
    /// asked it to: the room id of one it made, or why it didn't.
    ChannelSaved(Result<Option<String>, String>),
    /// Whether the backend took the change to this account's profile, or
    /// why not.
    ProfileSaved {
        server: Option<String>,
        result: Result<(), String>,
    },
    /// A Cordn backup merge into the live session finished; the counts are
    /// (coordinators, groups, messages) merged, or why it failed.
    BackupImported {
        result: Result<(usize, usize, usize), String>,
    },
    /// A Cordn backup was written to `path`, `encrypted` with a passphrase
    /// or readable by anyone who has the file; or why it wasn't written.
    /// The backup's contents are in that file alone: no event or state
    /// carries them.
    BackupExported {
        result: Result<BackupFile, String>,
    },
    /// Whether the folders and read markers were brought in line with the
    /// account's other devices when settings asked for it, or why not.
    DevicesSynced {
        result: Result<(), String>,
    },
    /// Something asked of a group from its details was done: what to say
    /// of it. What could not be done comes as [`Event::Error`].
    GroupDone(String),
    /// The media kept on disk was cleared: how many bytes that freed.
    MediaCacheCleared(u64),
    /// Whether this account left a group, by its room id, or why not.
    Left {
        place: String,
        result: Result<(), String>,
    },
    /// The invite link made to a channel, by its room id, or why none was
    /// made.
    InviteMade {
        room: String,
        result: Result<String, String>,
    },
    /// A picture [`Command::Pictures`] asked for, decoded.
    Picture {
        url: String,
        picture: Arc<Picture>,
    },
    Connected {
        user: String,
        trusted: bool,
        storage: &'static str,
    },
    Rooms(RoomIndex),
    /// Scrolling through a backlog changes only this room's counts.
    ReadProgress {
        room: String,
        unread: u64,
        mentions: u64,
    },
    /// The opening timeline starts its unread section at this visible item.
    /// The stored cursor itself can belong to a folded edit or reaction.
    FirstUnread {
        room: String,
        item: String,
    },
    Timeline {
        room: String,
        /// Shared, so a backend can send rows that didn't change again
        /// without copying them.
        messages: Vec<Arc<ChatMessage>>,
    },
    RoomError {
        room: String,
        message: String,
    },
    /// A page of history [`Command::Earlier`], [`Command::Later`] or
    /// [`Command::Around`] asked for, or a Discord channel's newest, is in
    /// the room's timeline, or why there's none.
    HistoryLoaded {
        room: String,
        direction: Direction,
        history: History,
    },
    /// The open room's joined members, by role and then name.
    Members {
        room: String,
        members: Result<Vec<ChatMember>, &'static str>,
    },
    /// The send queue accepted or refused a message; delivery shows on its timeline item.
    SendResult {
        room: String,
        body: String,
        result: Result<(), String>,
    },
    EditResult {
        room: String,
        item: String,
        result: Result<(), String>,
    },
    /// [`Command::Reactors`]'s page, or [`Command::Voters`]', or why it
    /// didn't come.
    Reactors {
        room: String,
        item: String,
        key: String,
        after: Option<String>,
        limit: u32,
        result: Result<Vec<Reactor>, String>,
    },
    /// [`Command::SendPoll`]'s poll went up in `room`, or why it didn't.
    PollPosted {
        room: String,
        result: Result<(), String>,
    },
    /// A message was forwarded to `room`, with the message added to it, or
    /// what fell short.
    Forwarded {
        room: String,
        result: Result<(), ForwardFailure>,
    },
    Saved {
        room: String,
        name: String,
        result: Result<(), &'static str>,
    },
    /// The picture [`Command::CopyAttachment`] downloaded: the file as it
    /// came, for the clipboard; or why it couldn't.
    Copied(Result<Vec<u8>, &'static str>),
    Sync(bool),
    Error(String),
    #[cfg(feature = "cordn")]
    Cordn(CordnSnapshot),
    /// The groups [`CordnCommand::LookUpPerson`] found `person` in, by room
    /// id.
    #[cfg(feature = "cordn")]
    CommonGroups {
        person: String,
        rooms: Vec<String>,
    },
    /// The account's secret key, for the person who asked to see it, sent
    /// this once; or `None` to stop showing it, which is also the answer
    /// when a remote signer holds the key.
    #[cfg(feature = "cordn")]
    SecretKey(Option<hushroom_cordn::secret::SecretString>),
    /// The URI another device pairs with, which holds a private key: sent
    /// once when asked for or when linked devices are enabled; or `None` to
    /// stop showing it.
    #[cfg(feature = "cordn")]
    PairingUri(Option<hushroom_cordn::secret::SecretString>),
    #[cfg(feature = "cordn")]
    AuthUrl(String),
    #[cfg(feature = "cordn")]
    ChessNip64Received {
        room: String,
        item: String,
        author: String,
        own: bool,
        chess: ChessNip64,
    },
    /// How a join by invite link [`CordnCommand::JoinByLink`] went, by the
    /// link as it was typed: the request reached the coordinator, or why
    /// not. Sent before the inbox poll a successful join follows.
    ///
    /// [`CordnCommand::JoinByLink`]: crate::cordn_chat::CordnCommand::JoinByLink
    #[cfg(feature = "cordn")]
    JoinLinkResult {
        link: String,
        result: Result<(), String>,
    },
    /// A room a join request by link was waiting on opened by itself once
    /// an admin let the account in; carries its room id.
    #[cfg(feature = "cordn")]
    RequestedRoomJoined(String),
    LoggedOut,
}

pub fn sort_members(members: &mut [ChatMember]) {
    members.sort_by(|a, b| {
        a.role
            .cmp(&b.role)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
}

/// Decode an image with dimension and allocation limits, then shrink it for
/// the timeline. A preview is a still: an animation shows its first frame,
/// and keeps neither its file nor a decoder, so a room of GIFs costs a
/// picture each and nothing redraws for them; the viewer plays one.
#[cfg(any(feature = "cordn", test))]
pub(crate) fn decode_preview(data: &[u8]) -> Option<Picture> {
    decode_kept_picture(data, PREVIEW_WIDTH, PREVIEW_HEIGHT, Kept::Nowhere, 0)
}

/// The still in `data`, or an animation's first frame, with the same limits
/// as [`decode_preview`], fitted to `width` by `height` and turned upright.
#[cfg(feature = "cordn")]
pub(crate) fn decode_still_picture(data: &[u8], width: u32, height: u32) -> Option<image::RgbaImage> {
    let reader = image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    decode_still(reader, width, height)
}

/// Decode a custom emoji or inline GIF at the size expressions show, as a
/// still like [`decode_preview`].
#[cfg(any(feature = "cordn", test))]
pub(crate) fn decode_expression_preview(data: &[u8]) -> Option<Picture> {
    decode_kept_picture(
        data,
        EXPRESSION_PREVIEW_WIDTH,
        EXPRESSION_PREVIEW_HEIGHT,
        Kept::Nowhere,
        0,
    )
}

/// Decode an image for the viewer, shrunk to fit a large window.
#[cfg(any(feature = "cordn", test))]
pub(crate) fn decode_view(data: &[u8]) -> Option<Picture> {
    decode_picture(data, VIEW_WIDTH, VIEW_HEIGHT)
}

/// Decode an image with dimension and allocation limits, shrunk to fit `width`
/// by `height`. A smaller image keeps its size: enlarging it would blur it
/// and cost memory, and the viewer sizes images from their own dimensions.
pub fn decode_picture(data: &[u8], width: u32, height: u32) -> Option<Picture> {
    decode_kept_picture(data, width, height, Kept::Nowhere, usize::MAX)
}

/// The picture in `file`, as [`decode_picture`] decodes one, read where it
/// is: none of it is copied to memory, and an animation's frames come from
/// the file as they show.
pub fn decode_picture_at(file: &std::path::Path, width: u32, height: u32) -> Option<Picture> {
    let opened = std::fs::File::open(file).ok()?;
    // SAFETY: Hushroom's own files, which nothing changes while they're read.
    let data = unsafe { memmap2::Mmap::map(&opened) }.ok()?;
    decode_kept_picture(&data, width, height, Kept::File(file), usize::MAX)
}

/// [`decode_picture`], with an animation reading its frames from `kept`
/// when it's `data`'s file, rather than from a copy of `data`. Kept
/// nowhere else, an animation longer than `most_animation_file` bytes shows
/// its first frame still rather than keeping its copy in memory.
fn decode_kept_picture(
    data: &[u8],
    width: u32,
    height: u32,
    kept: Kept<'_>,
    most_animation_file: usize,
) -> Option<Picture> {
    if data.len() <= SVG_MAX_BYTES
        && looks_like_svg(data)
        && let Some(picture) = decode_svg(data, width, height)
    {
        return Some(picture);
    }
    let reader = image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    if (!matches!(kept, Kept::Nowhere) || data.len() <= most_animation_file)
        && let Some(format) = reader.format()
        && let Some(animation) = decode_animation(data, format, width, height, kept)
    {
        return Some(animation);
    }
    let picture = decode_still(reader, width, height)?;
    Some(Picture {
        width: picture.width(),
        height: picture.height(),
        rgba: Pixels::new(picture.width(), picture.height(), picture.into_raw()),
        animation: None,
    })
}

/// SVG/XML text begins with `<`, optionally after a UTF-8 BOM and whitespace.
/// Keep this cheap sniff ahead of the raster decoder; parsing confirms SVG.
fn looks_like_svg(data: &[u8]) -> bool {
    if data.starts_with(&[0x1f, 0x8b]) {
        return true;
    }
    let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
    data.iter().find(|byte| !byte.is_ascii_whitespace()) == Some(&b'<')
}

/// A still picture, or an animation's first frame, fitted to `width` by
/// `height` and turned the way its EXIF orientation says.
fn decode_still(
    mut reader: image::ImageReader<std::io::Cursor<&[u8]>>,
    width: u32,
    height: u32,
) -> Option<image::RgbaImage> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    use image::ImageDecoder as _;
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    if decoder.total_bytes() > 256 * 1024 * 1024 {
        return None;
    }
    let mut decoded = image::DynamicImage::from_decoder(decoder).ok()?;
    // Browsers turn a phone picture the way its EXIF orientation says; the
    // sender's dimensions are for that picture, not the sideways pixels.
    decoded.apply_orientation(orientation);
    let picture = if decoded.width() > width || decoded.height() > height {
        decoded.thumbnail(width, height)
    } else {
        decoded
    };
    Some(picture.into_rgba8())
}

/// The picture in `data` decoded again for the viewer's zoom, still, with
/// its long side at most `side` and [`SHARP_VIEW_PIXELS`] pixels in all.
/// Its pixels are made as [`set_shown_pixels`] says, here, so the UI draws
/// them with no copy of its own and none made on its thread.
pub fn decode_shown_picture(data: &[u8], side: u32) -> Option<Picture> {
    let reader = || {
        image::ImageReader::new(std::io::Cursor::new(data))
            .with_guessed_format()
            .ok()
    };
    let (width, height) = reader()?.into_dimensions().ok()?;
    let fit = shown_side(width, height, side);
    let picture = decode_still(reader()?, fit, fit)?;
    let (width, height) = (picture.width(), picture.height());
    Some(Picture {
        width,
        height,
        rgba: Pixels::shown(width, height, picture.into_raw()),
        animation: None,
    })
}

/// The long side [`decode_shown_picture`] fits a `width` by `height`
/// picture to: `side` at most, and less when that would be more than
/// [`SHARP_VIEW_PIXELS`].
fn shown_side(width: u32, height: u32, side: u32) -> u32 {
    let long = f64::from(width.max(height));
    let area = f64::from(width) * f64::from(height);
    let most = SHARP_VIEW_PIXELS as f64;
    let by_area = if area > most {
        long * (most / area).sqrt()
    } else {
        long
    };
    (by_area.floor() as u32).clamp(1, side.max(1))
}

/// An SVG drawn to fit `width` by `height`, keeping its shape. External file
/// images are ignored; SVGs from rooms and messages are untrusted input.
pub fn decode_svg(data: &[u8], width: u32, height: u32) -> Option<Picture> {
    if data.len() > SVG_MAX_BYTES || width == 0 || height == 0 {
        return None;
    }
    use resvg::{tiny_skia, usvg};
    // Nested mode ignores linked local files, so decoding an SVG cannot read
    // arbitrary files from the user's machine.
    let tree = usvg::Tree::from_data_nested(data, &usvg::Options::default()).ok()?;
    let size = tree.size();
    let width = width.min(SVG_MAX_SIDE);
    let height = height.min(SVG_MAX_SIDE);
    let scale = (width as f32 / size.width()).min(height as f32 / size.height());
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let (w, h) = (
        ((size.width() * scale).round() as u32).clamp(1, width),
        ((size.height() * scale).round() as u32).clamp(1, height),
    );
    let mut pixmap = tiny_skia::Pixmap::new(w, h)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    // tiny-skia keeps premultiplied colour; pictures hold straight alpha.
    let rgba: Vec<u8> = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let pixel = pixel.demultiply();
            [pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()]
        })
        .collect();
    Some(Picture {
        width: w,
        height: h,
        rgba: Pixels::new(w, h, rgba),
        animation: None,
    })
}

/// An animated GIF, PNG or WebP, shrunk to fit `width` by `height`; none for
/// a still picture, or when its first frame fails. Only the first frame is
/// decoded: the others' timings come from their headers, so a long GIF opens
/// as fast as a short one, and a frame that fails later leaves the one
/// before it showing.
fn decode_animation(
    data: &[u8],
    format: image::ImageFormat,
    width: u32,
    height: u32,
    kept: Kept<'_>,
) -> Option<Picture> {
    use image::ImageFormat;
    let format = match format {
        ImageFormat::Gif => AnimationFormat::Gif,
        ImageFormat::Png => AnimationFormat::Png,
        ImageFormat::WebP => AnimationFormat::WebP,
        _ => return None,
    };
    let delays = frame_delays(data, format)?;
    (delays.len() > 1).then_some(())?;
    let ((full_width, full_height), mut frames) = image_frames(std::io::Cursor::new(data), format)?;
    let (width, height) = fit(full_width, full_height, width, height);
    let first = shrink(frames.next()?.ok()?.into_buffer(), width, height);
    Some(Picture {
        width,
        height,
        rgba: Pixels::new(width, height, first),
        animation: Some(Animation {
            delays,
            plays: if format == AnimationFormat::Png {
                apng_plays(data)
            } else {
                0
            },
            file: AnimationFile::of(data, kept),
            format,
        }),
    })
}

/// How long each frame of a GIF, an animated PNG or a WebP shows, in
/// milliseconds, read from the frames' headers without decoding a picture,
/// as the image crate gives them.
fn frame_delays(data: &[u8], format: AnimationFormat) -> Option<Vec<u32>> {
    let delays = match format {
        AnimationFormat::Gif => gif_delays(data),
        AnimationFormat::Png => apng_delays(data)?,
        AnimationFormat::WebP => webp_delays(data)?,
    };
    // Browsers show frames meant for under 20 ms for 100 ms.
    Some(
        delays
            .into_iter()
            .map(|delay| if delay < 20 { 100 } else { delay })
            .collect(),
    )
}

/// A GIF's frames' delays, which it gives in hundredths of a second, up to
/// the first that fails.
fn gif_delays(data: &[u8]) -> Vec<u32> {
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::Indexed);
    options.skip_frame_decoding(true);
    let Ok(mut decoder) = options.read_info(data) else {
        return vec![];
    };
    let mut delays = Vec::new();
    while let Ok(Some(frame)) = decoder.read_next_frame() {
        delays.push(u32::from(frame.delay) * 10);
    }
    delays
}

/// An animated PNG's frames' delays, from their `fcTL` chunks, as fractions
/// of a second; as many as its `acTL` says it has.
fn apng_delays(data: &[u8]) -> Option<Vec<u32>> {
    (data.get(..8)? == b"\x89PNG\r\n\x1a\n").then_some(())?;
    let number = |bytes: &[u8]| u16::from_be_bytes([bytes[0], bytes[1]]);
    let mut count = None;
    let mut delays = Vec::new();
    let mut at = 8usize;
    while let Some(header) = data.get(at..at + 8) {
        let size = u32::from_be_bytes(header[..4].try_into().ok()?) as usize;
        let body = data.get(at + 8..(at + 8).checked_add(size)?)?;
        match &header[4..] {
            b"acTL" => count = Some(u32::from_be_bytes(body.get(..4)?.try_into().ok()?)),
            b"fcTL" => {
                let numerator = u32::from(number(body.get(20..22)?));
                let denominator = match number(body.get(22..24)?) {
                    // As the standard says.
                    0 => 100,
                    denominator => u32::from(denominator),
                };
                delays.push(numerator * 1000 / denominator);
            }
            b"IEND" => break,
            _ => {}
        }
        // Then the chunk's checksum.
        at += 12 + size;
    }
    delays.truncate(usize::try_from(count?).ok()?);
    Some(delays)
}

/// How many times an animated PNG says it plays, from its `acTL` chunk; 0
/// for ever, as the standard says.
fn apng_plays(data: &[u8]) -> u32 {
    let mut at = 8usize;
    while let Some(header) = data.get(at..at + 8) {
        let Ok(size) = <[u8; 4]>::try_from(&header[..4]).map(u32::from_be_bytes) else {
            return 0;
        };
        if &header[4..] == b"acTL" {
            return data
                .get(at + 12..at + 16)
                .and_then(|plays| <[u8; 4]>::try_from(plays).ok())
                .map_or(0, u32::from_be_bytes);
        }
        if &header[4..] == b"IDAT" {
            return 0;
        }
        at += 12 + size as usize;
    }
    0
}

#[cfg(test)]
mod apng_plays_tests {
    use super::apng_plays;

    #[test]
    fn an_animated_png_says_how_many_times_it_plays() {
        let chunk = |name: &[u8; 4], body: &[u8]| {
            let mut bytes = (body.len() as u32).to_be_bytes().to_vec();
            bytes.extend_from_slice(name);
            bytes.extend_from_slice(body);
            bytes.extend_from_slice(&[0; 4]);
            bytes
        };
        let png = |plays: u32| {
            let mut data = b"\x89PNG\r\n\x1a\n".to_vec();
            data.extend(chunk(b"IHDR", &[0; 13]));
            let mut control = 2u32.to_be_bytes().to_vec();
            control.extend_from_slice(&plays.to_be_bytes());
            data.extend(chunk(b"acTL", &control));
            data.extend(chunk(b"IDAT", &[0]));
            data
        };
        assert_eq!(apng_plays(&png(1)), 1);
        assert_eq!(apng_plays(&png(0)), 0, "for ever");
        assert_eq!(apng_plays(b"not a picture"), 0);
    }
}

/// An animated WebP's frames' durations, in milliseconds, from their `ANMF`
/// chunks.
fn webp_delays(data: &[u8]) -> Option<Vec<u32>> {
    (data.get(..4)? == b"RIFF" && data.get(8..12)? == b"WEBP").then_some(())?;
    let mut delays = Vec::new();
    let mut at = 12usize;
    while let Some(header) = data.get(at..at + 8) {
        let size = u32::from_le_bytes(header[4..].try_into().ok()?) as usize;
        if &header[..4] == b"ANMF" {
            // After the frame's offset and size, three bytes each.
            let duration = data.get(at + 20..at + 23)?;
            delays.push(u32::from_le_bytes([
                duration[0],
                duration[1],
                duration[2],
                0,
            ]));
        }
        // Chunks are padded to an even size.
        at = at.checked_add(8 + size + size % 2)?;
    }
    Some(delays)
}

/// An animated GIF, PNG or WebP's size and frames, which decode as they're
/// taken; none for a still picture.
fn image_frames<'a>(
    cursor: impl std::io::BufRead + std::io::Seek + 'a,
    format: AnimationFormat,
) -> Option<((u32, u32), image::Frames<'a>)> {
    use image::{AnimationDecoder, ImageDecoder, codecs};
    // Every frame is drawn on a canvas of the full size, and a tiny file
    // can claim a huge one: these keep a sent animation from taking
    // gigabytes.
    const MAX_SIDE: u32 = 8192;
    const MAX_PIXELS: u64 = 4096 * 4096;
    let fits = |(w, h): (u32, u32)| {
        (w <= MAX_SIDE && h <= MAX_SIDE && u64::from(w) * u64::from(h) <= MAX_PIXELS)
            .then_some((w, h))
    };
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(256 * 1024 * 1024);
    match format {
        AnimationFormat::Gif => {
            let mut decoder = codecs::gif::GifDecoder::new(cursor).ok()?;
            let size = fits(decoder.dimensions())?;
            decoder.set_limits(limits).ok()?;
            Some((size, decoder.into_frames()))
        }
        AnimationFormat::Png => {
            let decoder = codecs::png::PngDecoder::with_limits(cursor, limits).ok()?;
            decoder.is_apng().ok()?.then_some(())?;
            let size = fits(decoder.dimensions())?;
            Some((size, decoder.apng().ok()?.into_frames()))
        }
        AnimationFormat::WebP => {
            let mut decoder = codecs::webp::WebPDecoder::new(cursor).ok()?;
            decoder.has_animation().then_some(())?;
            let size = fits(decoder.dimensions())?;
            decoder.set_limits(limits).ok()?;
            Some((size, decoder.into_frames()))
        }
    }
}

/// A frame as RGBA at `width` by `height`, which it's no smaller than.
fn shrink(frame: image::RgbaImage, width: u32, height: u32) -> Vec<u8> {
    if frame.dimensions() == (width, height) {
        frame.into_raw()
    } else {
        image::imageops::thumbnail(&frame, width, height).into_raw()
    }
}

/// `width` by `height` shrunk to fit `max_width` by `max_height`, never
/// enlarged, keeping its shape.
pub fn fit(width: u32, height: u32, max_width: u32, max_height: u32) -> (u32, u32) {
    let scale = f64::min(
        1.0,
        f64::min(
            f64::from(max_width) / f64::from(width),
            f64::from(max_height) / f64::from(height),
        ),
    );
    let side = |side: u32| ((f64::from(side) * scale).round() as u32).max(1);
    (side(width), side(height))
}

/// The first line of a Markdown body as plain text, for reply quotes.
pub fn plain_snippet(markdown: &str) -> String {
    use pulldown_cmark::{Event, Parser, TagEnd};
    let mut text = String::new();
    for event in Parser::new(markdown) {
        match event {
            Event::Text(part) | Event::Code(part) => text.push_str(&part),
            Event::SoftBreak | Event::HardBreak | Event::End(TagEnd::Paragraph)
                if !text.is_empty() =>
            {
                break;
            }
            _ => {}
        }
    }
    text
}

/// A Markdown body as plain text for a notification: its paragraphs and list items on
/// lines of their own, cut at about 300 characters.
pub fn notification_text(markdown: &str) -> String {
    use pulldown_cmark::{Event, Parser, TagEnd};
    const LIMIT: usize = 300;
    let mut text = String::new();
    for event in Parser::new(markdown) {
        match event {
            Event::Text(part) | Event::Code(part) => text.push_str(&part),
            Event::SoftBreak
            | Event::HardBreak
            | Event::End(TagEnd::Paragraph | TagEnd::Item | TagEnd::Heading(_))
                if !text.is_empty() && !text.ends_with('\n') =>
            {
                text.push('\n');
            }
            _ => {}
        }
    }
    let text = text.trim_end();
    match text.char_indices().nth(LIMIT) {
        Some((cut, _)) => format!("{}…", text[..cut].trim_end()),
        None => text.to_owned(),
    }
}

/// The accounts saved on this device, for the sign-in screen's picker:
/// every one that opens, then the locked ones. Always empty without Cordn.
pub fn saved_accounts(root: &std::path::Path) -> Vec<SavedAccount> {
    #[cfg(feature = "cordn")]
    {
        crate::cordn_chat::saved_accounts(root)
    }
    #[cfg(not(feature = "cordn"))]
    {
        let _ = root;
        Vec::new()
    }
}

/// The account `last-account` names when it still opens; always `None`
/// without Cordn.
pub fn last_account(root: &std::path::Path) -> Option<String> {
    #[cfg(feature = "cordn")]
    {
        crate::cordn_chat::last_account(root)
    }
    #[cfg(not(feature = "cordn"))]
    {
        let _ = root;
        None
    }
}

/// The account a start resumes without asking: `last-account`'s when it
/// still opens, else a sole resumable legacy account's while no
/// `accounts/` folder exists. Always `None` without Cordn.
pub fn startup_account(root: &std::path::Path) -> Option<String> {
    #[cfg(feature = "cordn")]
    {
        crate::cordn_chat::startup_account(root)
    }
    #[cfg(not(feature = "cordn"))]
    {
        let _ = root;
        None
    }
}

/// Whose account the sign-in screen offers to resume. Its public key, own
/// profile and picture copy are kept unsealed; a locked account still
/// shows them, with [`Self::locked_reason`] saying why it cannot open.
/// Nothing is fetched for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedAccount {
    /// The account's public key in lowercase hex, which `Start::Restore`
    /// and `Action::Restore` name it by.
    pub pubkey: String,
    /// The account's own profile name, when this device keeps one.
    pub name: Option<String>,
    /// The account's `npub1…`, shortened to its two ends.
    pub short_npub: String,
    /// Its profile picture's address, a plain column in the database; only
    /// cached copies of the picture itself are sealed. Used to find
    /// [`Self::picture_file`].
    pub picture: Option<String>,
    /// The small unsealed copy of that picture this device kept when it was
    /// last fetched, if there is one.
    pub picture_file: Option<std::path::PathBuf>,
    /// Why the account cannot be opened, when its key or chats stand in
    /// the way; `None` when it resumes.
    pub locked_reason: Option<String>,
    /// `last-account` names it: the account a start resumes.
    pub last_used: bool,
}

impl SavedAccount {
    /// Whether the account's key or store keeps it from opening.
    pub fn is_locked(&self) -> bool {
        self.locked_reason.is_some()
    }
}

/// Removes the small copies of saved accounts' pictures their folders keep
/// for the sign-in screen: Load avatars and banners was turned off.
pub fn forget_kept_picture(root: &std::path::Path) {
    #[cfg(feature = "cordn")]
    crate::cordn_chat::forget_kept_picture(root);
    #[cfg(not(feature = "cordn"))]
    let _ = root;
}

/// A new message that should notify the person, by their notification settings on its
/// network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    /// The conversation it came in.
    pub room: String,
    pub author: String,
    /// The message as plain text.
    pub body: String,
    /// The address of the author's picture; see [`Command::Pictures`].
    pub avatar: Option<String>,
    /// It mentions this account, rather than notifying as any message there does.
    pub mention: bool,
}

/// A calendar event that is about to start, to remind the person of: the
/// group it is in, and what to say of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reminder {
    pub room: String,
    pub body: String,
}

impl Reminder {
    /// What a reminder says when notifications are set not to show what a
    /// message says: an event's title is no less private than a message.
    pub const WITHOUT_ITS_TITLE: &str = "An event is about to start";
}

/// A notification ready to show: its conversation, a title naming who wrote where, the
/// message, and the author's picture when Hushroom has it.
#[derive(Clone, Debug)]
pub struct Alert {
    pub room: String,
    pub title: String,
    pub body: String,
    pub picture: Option<Arc<Picture>>,
    /// A call ringing this account, rather than a message.
    pub call: bool,
    /// A message mentioning this account.
    pub mention: bool,
    /// A calendar event about to start, rather than a message.
    pub reminder: bool,
}

impl Alert {
    /// The body of the notification: the message, or for privacy only that
    /// there is one. A call's says only that it's ringing.
    pub fn display_body(&self, show_text: bool) -> String {
        if show_text || self.call {
            self.body.clone()
        } else if self.reminder {
            Reminder::WITHOUT_ITS_TITLE.into()
        } else {
            "New message".into()
        }
    }
}

/// What woke the actor. Each network's own events are handled by its module.
// One lives at a time, on the actor's stack, so boxing would only add allocations.
#[allow(clippy::large_enum_variant)]
enum Wake {
    Command(Option<Command>),
    Voice(bool),
    #[cfg(feature = "cordn")]
    Cordn(crate::cordn_chat::Wake),
}

/// Debug builds trace the backend command loop to `dbg_backend.log` in the
/// data dir, so an emulator hang can be bisected after the fact.
#[cfg(debug_assertions)]
fn dbg_backend(root: &std::path::Path, line: impl AsRef<str>) {
    use std::io::Write;
    let path = root.join("dbg_backend.log");
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{ms} {}", line.as_ref());
    }
}

#[allow(unreachable_patterns)] // debug-only name maps may lag new variants
#[cfg(debug_assertions)]
fn command_name(command: &Command) -> String {
    match command {
        Command::Voice(_) => "Voice",
        Command::Pictures(_) => "Pictures",
        Command::Expressions(_) => "Expressions",
        Command::MediaPrivacy(_) => "MediaPrivacy",
        Command::LoadMedia { .. } => "LoadMedia",
        #[cfg(feature = "cordn")]
        Command::Cordn(c) => return format!("Cordn({})", cordn_command_name(c)),
        Command::EmbeddedNotes(_) => "EmbeddedNotes",
        Command::LastMessages(_) => "LastMessages",
        Command::Open(_) => "Open",
        Command::CloseRoom => "CloseRoom",
        Command::Send { .. } => "Send",
        Command::Edit { .. } => "Edit",
        Command::Forward { .. } => "Forward",
        Command::React { .. } => "React",
        Command::Reactors { .. } => "Reactors",
        Command::Vote { .. } => "Vote",
        Command::SendPoll { .. } => "SendPoll",
        Command::EndPoll { .. } => "EndPoll",
        Command::Voters { .. } => "Voters",
        Command::Delete { .. } => "Delete",
        Command::Pin { .. } => "Pin",
        Command::Retry { .. } => "Retry",
        Command::SaveAttachment { .. } => "SaveAttachment",
        Command::CopyAttachment { .. } => "CopyAttachment",
        Command::ViewImage { .. } => "ViewImage",
        Command::SharpImage { .. } => "SharpImage",
        Command::PlayVideo { .. } => "PlayVideo",
        Command::Video(_) => "Video",
        Command::PlayVoiceMessage { .. } => "PlayVoiceMessage",
        Command::PauseVoiceMessage => "PauseVoiceMessage",
        Command::FindPeople { .. } => "FindPeople",
        Command::Typing { .. } => "Typing",
        Command::MarkRead { .. } => "MarkRead",
        Command::SaveDraft { .. } => "SaveDraft",
        Command::Earlier(_) => "Earlier",
        Command::Later(_) => "Later",
        Command::Around { .. } => "Around",
        Command::Present(_) => "Present",
        Command::VisibleMessages { .. } => "VisibleMessages",
        Command::RetrySync => "RetrySync",
        Command::Logout => "Logout",
        Command::Park => "Park",
        _ => "?",
    }
    .to_owned()
}

#[allow(unreachable_patterns)] // debug-only name maps may lag new variants
#[cfg(all(debug_assertions, feature = "cordn"))]
fn cordn_command_name(command: &CordnCommand) -> &'static str {
    match command {
        CordnCommand::CreateGroup { .. } => "CreateGroup",
        CordnCommand::StartDm { .. } => "StartDm",
        CordnCommand::KeyPackageDirectory { .. } => "KeyPackageDirectory",
        CordnCommand::CheckReachable { .. } => "CheckReachable",
        CordnCommand::InviteMembers { .. } => "InviteMembers",
        CordnCommand::ShareInviteLink { .. } => "ShareInviteLink",
        CordnCommand::JoinByLink { .. } => "JoinByLink",
        CordnCommand::AcceptWelcome { .. } => "AcceptWelcome",
        CordnCommand::DeclineWelcome { .. } => "DeclineWelcome",
        CordnCommand::StopWaitingForJoin { .. } => "StopWaitingForJoin",
        CordnCommand::ApproveJoinRequest { .. } => "ApproveJoinRequest",
        CordnCommand::DeclineJoinRequest { .. } => "DeclineJoinRequest",
        CordnCommand::SetAutoApprove { .. } => "SetAutoApprove",
        CordnCommand::SetGreet { .. } => "SetGreet",
        CordnCommand::SetGreetText { .. } => "SetGreetText",
        CordnCommand::PinChat { .. } => "PinChat",
        CordnCommand::PollInbox => "PollInbox",
        CordnCommand::DismissAnsweredJoinRequests => "DismissAnsweredJoinRequests",
        CordnCommand::Pins { .. } => "Pins",
        CordnCommand::Search { .. } => "Search",
        CordnCommand::AddCoordinator { .. } => "AddCoordinator",
        CordnCommand::RemoveCoordinator { .. } => "RemoveCoordinator",
        CordnCommand::SetDefaultCoordinator { .. } => "SetDefaultCoordinator",
        CordnCommand::UpdateCoordinatorLabel { .. } => "UpdateCoordinatorLabel",
        CordnCommand::UpdateCoordinatorRelays { .. } => "UpdateCoordinatorRelays",
        CordnCommand::RediscoverCoordinatorRelays { .. } => "RediscoverCoordinatorRelays",
        CordnCommand::ReconnectRelay { .. } => "ReconnectRelay",
        CordnCommand::ReconcileCoordinator { .. } => "ReconcileCoordinator",
        CordnCommand::PostEvent { .. } => "PostEvent",
        CordnCommand::ReviseEvent { .. } => "ReviseEvent",
        CordnCommand::AnswerEvent { .. } => "AnswerEvent",
        CordnCommand::CancelEvent { .. } => "CancelEvent",
        CordnCommand::RefreshKeyPackages => "RefreshKeyPackages",
        CordnCommand::MakeKeyPackage { .. } => "MakeKeyPackage",
        CordnCommand::RemoveKeyPackage { .. } => "RemoveKeyPackage",
        CordnCommand::ReplaceLastResortKeyPackage { .. } => "ReplaceLastResortKeyPackage",
        CordnCommand::UseThisDeviceForInvitations { .. } => "UseThisDeviceForInvitations",
        CordnCommand::LeaveKeyPackageElsewhere { .. } => "LeaveKeyPackageElsewhere",
        CordnCommand::ClearUsedKeyPackages { .. } => "ClearUsedKeyPackages",
        CordnCommand::SaveRelaySettings { .. } => "SaveRelaySettings",
        CordnCommand::SaveCallServers { .. } => "SaveCallServers",
        CordnCommand::ResetRelaySettings => "ResetRelaySettings",
        CordnCommand::SyncNip65Relays => "SyncNip65Relays",
        CordnCommand::PublishNip65Relays => "PublishNip65Relays",
        CordnCommand::ClearMediaCache => "ClearMediaCache",
        CordnCommand::UpdateGroupMetadata { .. } => "UpdateGroupMetadata",
        CordnCommand::RemoveMember { .. } => "RemoveMember",
        CordnCommand::SetMemberAdmin { .. } => "SetMemberAdmin",
        CordnCommand::SyncGroup { .. } => "SyncGroup",
        CordnCommand::ClearSyncNotices { .. } => "ClearSyncNotices",
        CordnCommand::LeaveGroup { .. } => "LeaveGroup",
        CordnCommand::MuteChannel { .. } => "MuteChannel",
        CordnCommand::MuteChannelUntil { .. } => "MuteChannelUntil",
        CordnCommand::SaveFolders { .. } => "SaveFolders",
        CordnCommand::EnableMultiDevice => "EnableMultiDevice",
        CordnCommand::PairMultiDevice { .. } => "PairMultiDevice",
        CordnCommand::DisableMultiDevice => "DisableMultiDevice",
        CordnCommand::UnlinkMultiDevice => "UnlinkMultiDevice",
        CordnCommand::SetMdDevMode { .. } => "SetMdDevMode",
        CordnCommand::CheckMdHealth => "CheckMdHealth",
        CordnCommand::RotatePairingCode => "RotatePairingCode",
        CordnCommand::DismissSyncStopped => "DismissSyncStopped",
        CordnCommand::SyncStoppedShown => "SyncStoppedShown",
        CordnCommand::RevealPairingUri { .. } => "RevealPairingUri",
        CordnCommand::SyncFoldersNow => "SyncFoldersNow",
        CordnCommand::SetPetname { .. } => "SetPetname",
        CordnCommand::SaveProfile { .. } => "SaveProfile",
        CordnCommand::RevealSecretKey { .. } => "RevealSecretKey",
        CordnCommand::ExportBackup { .. } => "ExportBackup",
        CordnCommand::ExportChannelHistory { .. } => "ExportChannelHistory",
        CordnCommand::ImportBackup { .. } => "ImportBackup",
        CordnCommand::FetchPictures { .. } => "FetchPictures",
        CordnCommand::LookUpPerson { .. } => "LookUpPerson",
        CordnCommand::AddCustomEmoji { .. } => "AddCustomEmoji",
        CordnCommand::AddUserGif { .. } => "AddUserGif",
        CordnCommand::SendInlineGif { .. } => "SendInlineGif",
        CordnCommand::SendChessNip64 { .. } => "SendChessNip64",
        _ => "?",
    }
}

pub async fn run(
    root: PathBuf,
    start: Start,
    commands: UnboundedReceiver<Command>,
    events: UnboundedSender<Event>,
) {
    #[cfg(feature = "cordn")]
    {
        run_inner(
            root,
            start,
            commands,
            events,
            hushroom_cordn::runtime::TransportOverride::RealRelays,
        )
        .await;
    }
    #[cfg(not(feature = "cordn"))]
    run_inner(root, start, commands, events).await;
}

#[cfg(feature = "cordn")]
pub(crate) async fn run_with_cordn_transport(
    root: PathBuf,
    start: Start,
    commands: UnboundedReceiver<Command>,
    events: UnboundedSender<Event>,
    transport: hushroom_cordn::runtime::TransportOverride,
) {
    run_inner(root, start, commands, events, transport).await;
}

async fn run_inner(
    root: PathBuf,
    start: Start,
    mut commands: UnboundedReceiver<Command>,
    events: UnboundedSender<Event>,
    #[cfg(feature = "cordn")] cordn_transport: hushroom_cordn::runtime::TransportOverride,
) {
    #[cfg(debug_assertions)]
    dbg_backend(&root, "run_inner start");
    let remembered = root.join(voice::DEVICES);
    #[cfg(feature = "cordn")]
    let cordn_runtime = match crate::cordn_chat::open(&root, &start, cordn_transport, &events).await
    {
        Ok(rt) => Some(rt),
        Err(error) => {
            let _ = events.send(Event::Error(crate::cordn_chat::open_error_text(&error)));
            return;
        }
    };
    #[cfg(not(feature = "cordn"))]
    let cordn_present = false;
    #[cfg(feature = "cordn")]
    let cordn_present = cordn_runtime.is_some();

    // A sign-in either opened the account or said why not above.
    if !cordn_present {
        let _ = events.send(Event::Error(
            "No saved identity was found on this device.".into(),
        ));
        return;
    }
    let calls = voice::Calls {
        #[cfg(feature = "cordn")]
        cordn: cordn_runtime.clone(),
    };
    let Ok(mut voice) = voice::Controller::start_remembering(calls, Some(remembered)) else {
        let _ = events.send(Event::Error(
            "Could not start the voice worker. Restart Hushroom and retry.".into(),
        ));
        return;
    };
    #[cfg(feature = "cordn")]
    let account_pubkey = cordn_runtime.as_ref().map(|rt| rt.pubkey_hex());
    #[cfg(feature = "cordn")]
    let mut cordn = match cordn_runtime {
        Some(rt) => Some(crate::cordn_chat::Cordn::connect(rt, &events).await),
        None => None,
    };
    #[cfg(debug_assertions)]
    dbg_backend(&root, "connect done, entering loop");
    // Set when the loop ends by signing out or parking: `true` for an
    // explicit sign-out, which clears `last-account`; `false` for a park,
    // which leaves the account resumable.
    let mut sign_out = None::<bool>;

    // The actor waits on network events rather than polling the account or the UI.
    loop {
        let wake = {
            #[cfg(feature = "cordn")]
            let cordn_wake = async {
                match cordn.as_mut() {
                    Some(sc) => Wake::Cordn(sc.wait().await),
                    None => std::future::pending().await,
                }
            };
            #[cfg(not(feature = "cordn"))]
            let cordn_wake = std::future::pending::<Wake>();
            tokio::select! {
                command = commands.recv() => Wake::Command(command),
                changed = voice.states.changed(), if voice.states.has_changed().is_ok() => Wake::Voice(changed.is_ok()),
                wake = cordn_wake => wake,
            }
        };
        match wake {
            Wake::Command(None) => {
                #[cfg(debug_assertions)]
                dbg_backend(&root, "commands closed");
                break;
            }
            Wake::Command(Some(command)) => {
                #[cfg(debug_assertions)]
                let dbg_cmd_name = command_name(&command);
                #[cfg(debug_assertions)]
                dbg_backend(&root, format!("cmd {dbg_cmd_name} start"));
                match command.route() {
                    Route::Voice => {
                        if let Command::Voice(command) = command {
                            voice.command(command);
                        }
                    }
                    Route::Cordn => {
                        let is_logout = matches!(command, Command::Logout);
                        let is_park = matches!(command, Command::Park);
                        #[cfg(feature = "cordn")]
                        let ended = match cordn.as_mut() {
                            Some(sc) => {
                                let keep_going = sc.command(command, &events).await;
                                #[cfg(debug_assertions)]
                                dbg_backend(&root, format!("cmd {dbg_cmd_name} done"));
                                !keep_going
                            }
                            None => false,
                        };
                        #[cfg(not(feature = "cordn"))]
                        let ended = false;
                        if ended || is_logout || is_park {
                            // LoggedOut is sent once voice and sync have
                            // stopped, below, so the next account never starts
                            // while this one is still winding down.
                            #[cfg(debug_assertions)]
                            dbg_backend(
                                &root,
                                format!("loop break logout={is_logout} park={is_park}"),
                            );
                            sign_out = Some(is_logout);
                            break;
                        }
                    }
                }
            }
            Wake::Voice(changed) => {
                if changed {
                    let _ = events.send(Event::Voice(voice.states.borrow_and_update().clone()));
                }
            }
            #[cfg(feature = "cordn")]
            Wake::Cordn(wake) => {
                if let Some(sc) = cordn.as_mut() {
                    sc.handle(wake, &events).await;
                }
            }
        }
    }
    // Teardown is bounded: a stop that cannot finish — an aborted task that
    // never unwinds, a transport that will not drain — must not hold the
    // sign-in screen hostage behind "Signing out...".
    let voice_stopped =
        tokio::time::timeout(std::time::Duration::from_secs(10), voice.stop())
            .await
            .is_ok();
    #[cfg(debug_assertions)]
    dbg_backend(
        &root,
        format!("teardown voice {}", if voice_stopped { "done" } else { "TIMEOUT" }),
    );
    #[cfg(not(debug_assertions))]
    let _ = voice_stopped;
    #[cfg(feature = "cordn")]
    if let Some(sc) = cordn {
        let cordn_stopped =
            tokio::time::timeout(std::time::Duration::from_secs(10), sc.stop())
                .await
                .is_ok();
        #[cfg(debug_assertions)]
        dbg_backend(
            &root,
            format!(
                "teardown cordn {}",
                if cordn_stopped { "done" } else { "TIMEOUT" }
            ),
        );
        #[cfg(not(debug_assertions))]
        let _ = cordn_stopped;
    }
    if let Some(explicit) = sign_out {
        #[cfg(feature = "cordn")]
        if explicit
            && let Some(pubkey) = &account_pubkey
        {
            crate::cordn_chat::clear_last_account(&root, pubkey);
        }
        #[cfg(debug_assertions)]
        dbg_backend(&root, "send LoggedOut");
        let _ = events.send(Event::LoggedOut);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outgoing(name: &str, caption: &str) -> OutgoingFile {
        OutgoingFile {
            caption: caption.into(),
            ..PathBuf::from(name).into()
        }
    }

    #[test]
    fn the_text_captions_the_first_file_and_the_rest_carry_their_own() {
        let one = [outgoing("a.png", "")];
        assert_eq!(file_captions("hi", &one), ["hi"]);
        assert!(!text_goes_apart("hi", &one), "the file carries it");

        let several = [
            outgoing("a.png", ""),
            outgoing("b.png", "second"),
            outgoing("c.png", ""),
        ];
        assert_eq!(
            file_captions("hi", &several),
            ["hi", "second", ""],
            "cordn.net puts the text on the first file, not the last"
        );
        assert!(!text_goes_apart("hi", &several));

        assert_eq!(
            file_captions("", &several),
            ["", "second", ""],
            "no text leaves the first file bare"
        );
        assert!(!text_goes_apart("", &several));
        assert!(!text_goes_apart("  ", &[]), "nothing to send apart");
        assert!(text_goes_apart("hi", &[]), "text alone is a message");
    }

    /// Custom emoji in the text no longer send it apart: the first file's
    /// message carries their tags, as cordn.net sends them.
    #[test]
    fn text_with_custom_emoji_rides_on_the_first_file() {
        let several = [outgoing("a.png", ""), outgoing("b.png", "second :cat:")];
        assert_eq!(
            file_captions("hi :party:", &several),
            ["hi :party:", "second :cat:"]
        );
        assert!(!text_goes_apart("hi :party:", &several));
    }

    #[test]
    fn a_first_file_with_its_own_caption_sends_the_text_apart() {
        let files = [outgoing("a.png", "own"), outgoing("b.png", "")];
        assert_eq!(file_captions("hi", &files), ["own", ""]);
        assert!(text_goes_apart("hi", &files));
        assert!(!text_goes_apart("", &files));
    }

    #[test]
    fn the_draft_captions_the_first_file_not_sent_inline() {
        let staged = |shrunk: &[bool]| -> Vec<Staged> {
            shrunk
                .iter()
                .map(|&shrink_inline| Staged {
                    path: PathBuf::from("a.png"),
                    name: "a.png".into(),
                    size: 1,
                    image: true,
                    spoiler: false,
                    shrink_inline,
                    caption: String::new(),
                })
                .collect()
        };
        assert_eq!(draft_caption_index(&staged(&[])), None);
        assert_eq!(draft_caption_index(&staged(&[false, false])), Some(0));
        assert_eq!(draft_caption_index(&staged(&[true, false])), Some(1));
        assert_eq!(draft_caption_index(&staged(&[true, true])), None);
    }

    /// An animated GIF of `count` frames of one colour each, 50 ms apiece.
    fn gif(side: u32, count: u8) -> Vec<u8> {
        gif_sized(side, side, count)
    }

    fn gif_sized(width: u32, height: u32, count: u8) -> Vec<u8> {
        let mut data = Vec::new();
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut data);
            for index in 0..count {
                let shade = image::Rgba([index.wrapping_mul(20), 0, 0, 255]);
                let frame = image::Frame::from_parts(
                    image::RgbaImage::from_pixel(width, height, shade),
                    0,
                    0,
                    image::Delay::from_numer_denom_ms(50, 1),
                );
                encoder.encode_frame(frame).unwrap();
            }
        }
        data
    }

    #[test]
    fn voice_commands_go_to_the_call_and_the_rest_to_the_account() {
        let room = "staircase:g1".to_owned();
        for (command, route) in [
            (Command::Open(room.clone()), Route::Cordn),
            (Command::CloseRoom, Route::Cordn),
            (
                Command::Send {
                    room: room.clone(),
                    body: "hi".into(),
                    reply: None,
                    options: Default::default(),
                    files: vec![],
                },
                Route::Cordn,
            ),
            (Command::Earlier(room.clone()), Route::Cordn),
            (Command::MarkRead { room: room.clone() }, Route::Cordn),
            (Command::Voice(voice::Command::Leave), Route::Voice),
            (Command::Logout, Route::Cordn),
            #[cfg(feature = "cordn")]
            (Command::Cordn(CordnCommand::PollInbox), Route::Cordn),
        ] {
            assert_eq!(command.route(), route);
        }
    }

    /// A JPEG with one EXIF orientation entry. The decoder is trusted with
    /// JPEG encoding; the test controls only the metadata browsers honor.
    fn jpeg_with_exif_orientation(orientation: u16) -> Vec<u8> {
        let pixels = image::RgbImage::from_fn(2, 1, |x, _| image::Rgb([x as u8 * 80, 20, 40]));
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
            .encode_image(&pixels)
            .unwrap();

        let mut exif = b"Exif\0\0".to_vec();
        exif.extend_from_slice(b"II");
        exif.extend_from_slice(&42u16.to_le_bytes());
        exif.extend_from_slice(&8u32.to_le_bytes());
        exif.extend_from_slice(&1u16.to_le_bytes());
        exif.extend_from_slice(&0x0112u16.to_le_bytes());
        exif.extend_from_slice(&3u16.to_le_bytes());
        exif.extend_from_slice(&1u32.to_le_bytes());
        exif.extend_from_slice(&orientation.to_le_bytes());
        exif.extend_from_slice(&0u16.to_le_bytes());
        exif.extend_from_slice(&0u32.to_le_bytes());
        let length = (exif.len() + 2) as u16;

        let mut out = jpeg[..2].to_vec();
        out.extend_from_slice(&[0xff, 0xe1]);
        out.extend_from_slice(&length.to_be_bytes());
        out.extend_from_slice(&exif);
        out.extend_from_slice(&jpeg[2..]);
        out
    }

    #[test]
    fn decode_picture_applies_exif_orientation_before_sizing() {
        let picture = decode_picture(&jpeg_with_exif_orientation(6), 20, 20).unwrap();
        assert_eq!((picture.width, picture.height), (1, 2));
        let plain = decode_picture(&jpeg_with_exif_orientation(1), 20, 20).unwrap();
        assert_eq!((plain.width, plain.height), (2, 1));
    }

    #[test]
    fn a_preview_keeps_no_long_animation_file_in_memory() {
        let data = gif(8, 3);
        let playing = decode_kept_picture(&data, 360, 270, Kept::Nowhere, data.len()).unwrap();
        assert!(playing.animation.is_some());
        assert!(playing.heap_bytes() >= data.len(), "its file is in memory");

        // One byte over: its first frame, still, and no copy of the file.
        let still = decode_kept_picture(&data, 360, 270, Kept::Nowhere, data.len() - 1).unwrap();
        assert!(still.animation.is_none());
        assert_eq!((still.width, still.height), (playing.width, playing.height));
        assert_eq!(still.heap_bytes(), still.rgba.len());
    }

    #[test]
    fn previews_and_expressions_of_an_animation_are_stills() {
        let data = gif(8, 3);
        for still in [decode_preview(&data), decode_expression_preview(&data)] {
            let still = still.unwrap();
            assert!(still.animation.is_none());
            assert_eq!(still.heap_bytes(), still.rgba.len());
        }
        assert!(decode_view(&data).unwrap().animation.is_some(), "the viewer plays it");
    }

    #[test]
    fn decodes_animations_a_frame_at_a_time() {
        let picture = decode_picture(&gif(8, 3), 360, 270).unwrap();
        assert_eq!(picture.animation.as_ref().unwrap().delays, [50; 3]);
        let frames: Vec<_> = picture.frames().collect();
        assert_eq!(frames.len(), 3);
        assert_eq!(*picture.rgba, frames[0]);
        assert_eq!(frames[2][0], 40);
        // Shrunk to fit, keeping their shape; again from the start.
        let wide = decode_picture(&gif_sized(600, 300, 30), 360, 270).unwrap();
        assert_eq!((wide.width, wide.height), (360, 180));
        assert_eq!(wide.animation.as_ref().unwrap().delays.len(), 30);
        assert!(wide.frames().all(|frame| frame.len() == 360 * 180 * 4));
        assert_eq!(wide.frames().count(), 30);
        // A still picture has no frames.
        let still = decode_picture(&gif(8, 1), 360, 270).unwrap();
        assert!(still.animation.is_none() && still.frames().next().is_none());
    }

    #[test]
    fn reads_frame_timings_as_the_decoders_give_them() {
        let decoded = |data: &[u8], format: AnimationFormat| -> Vec<u32> {
            let (_, frames) = image_frames(std::io::Cursor::new(data), format).unwrap();
            frames
                .map(|frame| {
                    let (numerator, denominator) = frame.unwrap().delay().numer_denom_ms();
                    let delay = numerator / denominator;
                    if delay < 20 { 100 } else { delay }
                })
                .collect()
        };
        // A GIF's, some too short to be meant.
        let mut gif = Vec::new();
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut gif);
            for (index, delay) in [0u32, 30, 70, 10, 1000].into_iter().enumerate() {
                let shade = image::Rgba([index as u8 * 40, 0, 0, 255]);
                encoder
                    .encode_frame(image::Frame::from_parts(
                        image::RgbaImage::from_pixel(8, 6, shade),
                        0,
                        0,
                        image::Delay::from_numer_denom_ms(delay, 1),
                    ))
                    .unwrap();
            }
        }
        let delays = frame_delays(&gif, AnimationFormat::Gif).unwrap();
        assert_eq!(delays, [100, 30, 70, 100, 1000]);
        assert_eq!(delays, decoded(&gif, AnimationFormat::Gif));
        // An animated PNG's, as fractions of a second.
        let mut apng = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut apng, 4, 4);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_animated(3, 0).unwrap();
            let mut writer = encoder.write_header().unwrap();
            for (numerator, denominator) in [(1, 3), (7, 0), (1, 100)] {
                writer.set_frame_delay(numerator, denominator).unwrap();
                writer.write_image_data(&[90; 4 * 4 * 4]).unwrap();
            }
            writer.finish().unwrap();
        }
        let delays = frame_delays(&apng, AnimationFormat::Png).unwrap();
        assert_eq!(delays, [333, 70, 100]);
        assert_eq!(delays, decoded(&apng, AnimationFormat::Png));
        // A WebP's, from the fake's GIFs.
        let webp = include_bytes!("../../../testing/fixtures/gifs/wave.webp");
        let delays = frame_delays(webp, AnimationFormat::WebP).unwrap();
        assert_eq!(delays.len(), 8);
        assert_eq!(delays, decoded(webp, AnimationFormat::WebP));
        // Something else has none.
        assert!(frame_delays(b"RIFF", AnimationFormat::WebP).is_none());
        assert!(frame_delays(&gif, AnimationFormat::Png).is_none());
        assert!(
            frame_delays(b"GIF89a", AnimationFormat::Gif)
                .unwrap()
                .is_empty()
        );
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut data = Vec::new();
        image::RgbaImage::new(width, height)
            .write_to(
                &mut std::io::Cursor::new(&mut data),
                image::ImageFormat::Png,
            )
            .unwrap();
        data
    }

    #[test]
    fn notification_text_keeps_lines_and_cuts_long_messages() {
        assert_eq!(
            notification_text("**Bold** start\n\n- one\n- `two`"),
            "Bold start\none\ntwo"
        );
        let long = "word ".repeat(100);
        let text = notification_text(&long);
        assert!(text.ends_with('…') && text.chars().count() <= 301);
    }

    #[test]
    fn pictures_shrink_to_fit_but_never_grow() {
        let small = decode_view(&png(800, 500)).unwrap();
        assert_eq!((small.width, small.height), (800, 500));
        let large = decode_view(&png(3840, 1200)).unwrap();
        assert_eq!((large.width, large.height), (1920, 600));
        let preview = decode_preview(&png(800, 500)).unwrap();
        // Discord's previews go up to 550 by 400.
        assert_eq!((preview.width, preview.height), (550, 344));
        let expression = decode_expression_preview(&png(800, 500)).unwrap();
        assert_eq!((expression.width, expression.height), (160, 100));
    }

    #[test]
    fn a_zoomed_copy_is_capped_by_its_side_and_its_pixels() {
        // A 4:3 or 3:2 photo keeps the whole side; a squarer one is held
        // to the same number of pixels; a small one never grows.
        assert_eq!(shown_side(4000, 3000, SHARP_VIEW_MOST), 4000);
        assert_eq!(shown_side(8192, 6144, SHARP_VIEW_MOST), 4096);
        assert_eq!(shown_side(6000, 4000, SHARP_VIEW_MOST), 4096);
        let square = shown_side(6000, 6000, SHARP_VIEW_MOST);
        assert_eq!(square, 3547);
        assert!(u64::from(square) * u64::from(square) <= SHARP_VIEW_PIXELS);
        assert_eq!(shown_side(6000, 4000, 2048), 2048);
        assert_eq!(shown_side(800, 500, SHARP_VIEW_MOST), 800);

        let shown = decode_shown_picture(&png(1200, 1000), 600).unwrap();
        assert_eq!((shown.width, shown.height), (600, 500));
        assert_eq!(shown.rgba.len(), 600 * 500 * 4);
        assert!(shown.animation.is_none());
    }

    #[test]
    fn an_svg_is_drawn_to_fit_keeping_its_shape() {
        let svg = br##"<svg viewBox="0 0 156 100" xmlns="http://www.w3.org/2000/svg" width="156" height="100">
            <rect width="156" height="100" fill="#ff0000"/></svg>"##;
        let picture = decode_svg(svg, 128, 128).unwrap();
        assert_eq!((picture.width, picture.height), (128, 82));
        assert_eq!(&picture.rgba[..4], &[255, 0, 0, 255]);
        let room_picture = decode_picture(svg, 128, 128).unwrap();
        assert_eq!((room_picture.width, room_picture.height), (128, 82));
        assert_eq!(&room_picture.rgba[..4], &[255, 0, 0, 255]);
        let preview = decode_preview(svg).expect("room SVG previews decode");
        assert!(preview.width <= PREVIEW_WIDTH && preview.height <= PREVIEW_HEIGHT);

        let mut with_xml_prolog = b"\xef\xbb\xbf<?xml version=\"1.0\"?>\n".to_vec();
        with_xml_prolog.extend_from_slice(svg);
        assert!(decode_picture(&with_xml_prolog, 128, 128).is_some());

        assert!(decode_svg(b"<svg", 128, 128).is_none());
        assert!(decode_svg(svg, 0, 128).is_none());

        let external_image = br##"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4">
            <image href="file:///etc/passwd" width="4" height="4"/></svg>"##;
        let no_external_image = decode_svg(external_image, 4, 4).unwrap();
        assert_eq!(&no_external_image.rgba[..4], &[0, 0, 0, 0]);

        let oversized = vec![b' '; SVG_MAX_BYTES + 1];
        assert!(decode_svg(&oversized, 128, 128).is_none());
    }

    #[test]
    fn an_svg_wraps_a_png_it_carries_as_data() {
        // A one-pixel PNG inside the SVG's own document, the way favicons
        // and badge SVGs carry the picture they round.
        const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8\
            z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        for link in [
            format!(r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 4 4">
                <image width="4" height="4" xlink:href="data:image/png;base64,{PIXEL}"/></svg>"##),
            format!(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 4 4">
                <image width="4" height="4" href="data:image/png;base64,{PIXEL}"/></svg>"##),
        ] {
            let picture = decode_svg(link.as_bytes(), 4, 4).expect("the SVG parses");
            let opaque = picture.rgba.chunks(4).filter(|px| px[3] > 0).count();
            assert!(opaque > 0, "the embedded PNG drew nothing");
        }
    }

    #[test]
    fn reply_snippets_are_the_first_line_without_markdown() {
        assert_eq!(
            plain_snippet(
                "Welcome to **Yapfast**, with `code` and a [link](https://matrix.org)\nsecond line"
            ),
            "Welcome to Yapfast, with code and a link"
        );
        assert_eq!(plain_snippet("plain"), "plain");
        assert_eq!(plain_snippet(""), "");
    }

    fn attachment(name: &str, placement: Placement) -> Attachment {
        Attachment {
            name: name.to_owned(),
            size: None,
            image: false,
            dimensions: None,
            preview: None,
            preview_failed: false,
            placement,
            spoiler: false,
            video: false,
            gif: None,
            url: None,
            description: None,
        }
    }

    #[test]
    fn a_message_without_files_offers_no_download() {
        let message = ChatMessage {
            body: "hello".to_owned(),
            ..ChatMessage::default()
        };
        assert!(message.downloads().is_empty());
    }

    #[test]
    fn a_single_file_is_simply_download() {
        let mut picture = attachment("hushroom-wire-mockup.webp", Placement::Message);
        picture.image = true;
        let message = ChatMessage {
            attachments: vec![picture],
            ..ChatMessage::default()
        };
        assert_eq!(message.downloads(), [(0, "Download".to_owned())]);
    }

    #[test]
    fn a_deleted_message_offers_no_download() {
        let message = ChatMessage {
            deleted: true,
            attachments: vec![attachment("notes.pdf", Placement::Message)],
            ..ChatMessage::default()
        };
        assert!(message.downloads().is_empty());
    }

    #[test]
    fn several_files_are_each_named_by_their_index_in_the_message() {
        let mut video = attachment("clip.mp4", Placement::Message);
        video.video = true;
        let message = ChatMessage {
            attachments: vec![
                attachment("voice.m4a", Placement::Message),
                video,
                // A picture of an event it refers to, drawn in that card:
                // still saved by its place among all the attachments.
                attachment("linked.png", Placement::Embed(0)),
            ],
            ..ChatMessage::default()
        };
        assert_eq!(
            message.downloads(),
            [
                (0, "Download voice.m4a".to_owned()),
                (1, "Download clip.mp4".to_owned()),
                (2, "Download linked.png".to_owned()),
            ]
        );
    }

    #[test]
    fn files_of_one_name_are_numbered_apart() {
        let message = ChatMessage {
            attachments: vec![
                attachment("image.png", Placement::Message),
                attachment("image.png", Placement::Message),
                attachment("other.png", Placement::Message),
            ],
            ..ChatMessage::default()
        };
        assert_eq!(
            message.downloads(),
            [
                (0, "Download image.png".to_owned()),
                (1, "Download image.png (2)".to_owned()),
                (2, "Download other.png".to_owned()),
            ]
        );
    }
}
