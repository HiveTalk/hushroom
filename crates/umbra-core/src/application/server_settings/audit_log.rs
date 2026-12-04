//! Audit Log, as Discord's server settings show it: who did what, newest
//! first, with the lines each row's arrow opens. Each page Discord sends is
//! put into Discord's sentences once, as it arrives, and only those are
//! kept. The templates are Discord's own, from its web client; see "Audit
//! Log" in docs/discord/server-settings.md.

use std::collections::HashMap;


use crate::chat::{AuditQuery, AuditUser};

/// How many entries Discord sends at a time; a page this long may have
/// older ones.
pub const AUDIT_PAGE: usize = 50;

/// Discord's "Filter by Action", in its order: each action's number and
/// name.
pub const AUDIT_ACTIONS: [(u16, &str); 68] = [
    (1, "Update Server"),
    (10, "Create Channel"),
    (11, "Update Channel"),
    (12, "Delete Channel"),
    (13, "Create Channel Permissions"),
    (14, "Update Channel Permissions"),
    (15, "Delete Channel Permissions"),
    (16, "Move Channel"),
    (20, "Kick Member"),
    (21, "Prune Members"),
    (22, "Ban Member"),
    (23, "Unban Member"),
    (24, "Update Member"),
    (25, "Update Member Roles"),
    (26, "Move Member"),
    (27, "Disconnect Member"),
    (28, "Add Bot"),
    (110, "Create Thread"),
    (111, "Update Thread"),
    (112, "Delete Thread"),
    (30, "Create Role"),
    (31, "Update Role"),
    (32, "Delete Role"),
    (33, "Move Role"),
    (163, "Create Customization Question"),
    (164, "Update Customization Question"),
    (165, "Delete Customization Question"),
    (166, "Create Onboarding"),
    (167, "Update Onboarding"),
    (190, "Create Server Guide"),
    (191, "Update Server Guide"),
    (40, "Create Invite"),
    (41, "Update Invite"),
    (42, "Delete Invite"),
    (50, "Create Webhook"),
    (51, "Update Webhook"),
    (52, "Delete Webhook"),
    (60, "Create Emoji"),
    (61, "Update Emoji"),
    (62, "Delete Emoji"),
    (72, "Delete Messages"),
    (73, "Bulk Delete Messages"),
    (74, "Pin Message"),
    (75, "Unpin Message"),
    (80, "Create Integration"),
    (81, "Update Integration"),
    (82, "Delete Integration"),
    (90, "Create Sticker"),
    (91, "Update Sticker"),
    (92, "Delete Sticker"),
    (83, "Start Stage"),
    (84, "Update Stage"),
    (85, "End Stage"),
    (100, "Create Event"),
    (101, "Update Event"),
    (102, "Cancel Event"),
    (121, "Update Command Permissions"),
    (143, "AutoMod Block Message"),
    (140, "Create AutoMod Rule"),
    (141, "Update AutoMod Rule"),
    (142, "Cancel AutoMod Rule"),
    (171, "Feature Item on Home"),
    (172, "Remove Item from Home"),
    (130, "Create Soundboard Sound"),
    (131, "Update Soundboard Sound"),
    (132, "Delete Soundboard Sound"),
    (192, "Create Voice Channel Status"),
    (193, "Delete Voice Channel Status"),
];

/// A piece of a sentence: plain, in bold, or a time in bold, which the
/// screen words as "Today at 16:20".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Span<'a> {
    Text(&'a str),
    Bold(&'a str),
    /// Unix seconds.
    Time(u64),
}

/// Marks bold in [`Words`], and a time's start and end.
const BOLD: char = '\u{1}';
const TIME: char = '\u{2}';

/// A sentence of Audit Log's, held as one string: a row holds only this,
/// not a string for each of its pieces.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Words(String);

impl Words {

    /// The sentence's pieces, in order.
    pub fn spans(&self) -> impl Iterator<Item = Span<'_>> {
        let mut rest = self.0.as_str();
        std::iter::from_fn(move || {
            let mut chars = rest.chars();
            let mark = chars.next()?;
            let (inside, after) = if mark == BOLD || mark == TIME {
                let inside = chars.as_str();
                let end = inside.find(mark).unwrap_or(inside.len());
                (&inside[..end], inside.get(end + 1..).unwrap_or_default())
            } else {
                let end = rest.find([BOLD, TIME]).unwrap_or(rest.len());
                (&rest[..end], &rest[end..])
            };
            rest = after;
            Some(match mark {
                BOLD => Span::Bold(inside),
                TIME => Span::Time(inside.parse().unwrap_or_default()),
                _ => Span::Text(inside),
            })
        })
    }
}

/// Whether an action made, changed or removed something, which colours
/// its lines' numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditKind {
    Create,
    Update,
    Delete,
}

/// A line a row's arrow opens, and the items under it, such as the
/// permissions a role was granted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditLine {
    pub words: Words,
    pub items: Vec<String>,
}

/// A row of Audit Log: an entry, or several close together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditRow {
    /// Its oldest entry's id, from which an older page starts.
    pub id: u64,
    /// Who did it, in [`AuditLogPage::actors`]; none for AutoMod, or
    /// someone Discord didn't name.
    pub actor: Option<u32>,
    pub title: Words,
    /// When its first and last entries were, in Unix seconds.
    pub start: u64,
    pub end: u64,
    pub kind: AuditKind,
    pub lines: Vec<AuditLine>,
}

/// Something done on Audit Log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuditInput {
    /// Shows only what a user did, by id, or everyone's.
    User(Option<String>),
    /// Shows only an action, by its number, or all.
    Action(Option<u16>),
    /// Fetches older entries.
    More,
    /// Opens a row's lines, by its place in the list, or closes them.
    Toggle(usize),
}

/// Audit Log, as fetched so far.
#[derive(Clone, Debug, Default)]
pub struct AuditLogPage {
    pub rows: Vec<AuditRow>,
    /// Discord may have older entries.
    pub older: bool,
    /// What Discord is asked for.
    pub asking: Option<AuditQuery>,
    pub user: Option<String>,
    pub action: Option<u16>,
    /// Who the fetched entries name as having done something, for the
    /// user filter, by id.
    pub actors: Vec<(String, AuditUser)>,
    /// The row whose lines show, by its place in the list.
    pub open: Option<usize>,
    /// Discord didn't send the newest entries.
    pub failed: bool,
    /// The names of things the fetched entries deleted, by id.
    deleted: HashMap<String, String>,
}

impl AuditLogPage {
    /// Waiting for Discord.
    pub fn fetching(&self) -> bool {
        self.asking.is_some()
    }

}

#[cfg(test)]
mod tests {
    use super::*;

}
