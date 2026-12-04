//! Messages only this account sees, which an app sent as its answer
//! (EPHEMERAL, `1 << 6`): "Only you can see this · Dismiss message".
//! Dismissing one asks Discord nothing, as there's no endpoint for it: the
//! channel lets go of it, and none is ever kept on disk
//! (`discord_text/open_channel.rs`).

use super::*;

impl Application {
}
