
pub(crate) const PREFIX: &str = "discord:";
/// Discord channels kept after closing, so going back to one shows it at
/// once, and of each, the newest messages kept. Decoded previews use one
/// eight MiB cache across these channels and come back from disk after eviction.
pub const KEPT_CHANNELS: usize = 40;
pub const KEPT_MESSAGES: usize = 200;

/// The games this device names itself: an executable, by file name or full
/// path, and the game to show for it. Detection running takes them at once.
pub fn set_custom_games(games: &[(String, String)]) {
    let _ = games;
}

/// The categories message requests are listed under in the DM list.
pub const REQUESTS: &str = "Message requests";
pub const SPAM: &str = "Spam";

/// The server part of a DM's room id.
pub const DM_GUILD: &str = "@me";

pub fn server_id(guild: &str) -> String {
    format!("{PREFIX}{guild}")
}

pub fn room_id(guild: &str, channel: &str) -> String {
    format!("{PREFIX}{guild}:{channel}")
}

/// The sender of a Discord user's messages in Umbra's timeline.
pub fn sender_id(user: &str) -> String {
    format!("{PREFIX}{user}")
}

/// The Discord user a timeline message's sender names; none for Matrix.
pub fn sender_user(sender: &str) -> Option<&str> {
    sender.strip_prefix(PREFIX)
}

/// The Discord server and channel of a channel's room id.
pub fn parse_room(id: &str) -> Option<(&str, &str)> {
    id.strip_prefix(PREFIX)?.split_once(':')
}

/// The Discord server a server id names, as [`server_id`] makes it.
pub fn parse_server(id: &str) -> Option<&str> {
    id.strip_prefix(PREFIX).filter(|guild| !guild.contains(':'))
}

/// A custom status or what someone is doing, as it shows: the address of the
/// picture of the custom emoji it starts with, and its words. See
/// `umbra_discord::member_list::activity`.
pub fn status_parts(status: &str) -> (Option<String>, &str) {
    (None, status)
}

/// The address of a custom emoji's picture; none in a build without Discord.
pub fn emoji_picture(id: &str) -> Option<String> {
    {
        let _ = id;
        None
    }
}

/// Where a Discord message's item falls in its channel: its snowflake.
pub fn item_order(item: &str) -> Option<u64> {
    item.strip_prefix("d:")?.parse().ok()
}

