use std::sync::Arc;

use anthos_core::Theme;
use gpui::{px, App, ElementId, Hsla, IntoElement, Pixels, SharedString, Window};

/// Live activity status for a collaborator or autonomous subagent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum PresenceActivity {
    #[default]
    Online,
    Typing,
    ExecutingTool,
    Reviewing,
    Away,
}

impl PresenceActivity {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Online => "Online",
            Self::Typing => "Typing…",
            Self::ExecutingTool => "Running tool",
            Self::Reviewing => "Reviewing",
            Self::Away => "Away",
        }
    }

    pub fn indicator_color(self, theme: &Theme) -> Hsla {
        match self {
            Self::Online => theme.status_success(),
            Self::Typing => theme.chart[2],
            Self::ExecutingTool => theme.primary,
            Self::Reviewing => theme.chart[3],
            Self::Away => theme.status_warning(),
        }
    }
}

/// A human collaborator or autonomous AI subagent in a shared workspace session.
#[derive(Clone, Debug)]
pub struct PresencePeer {
    pub id: SharedString,
    pub name: SharedString,
    pub initials: SharedString,
    pub is_agent: bool,
    pub activity: PresenceActivity,
    pub detail: Option<SharedString>,
    pub color_slot: usize,
}

impl PresencePeer {
    pub fn human(id: impl Into<SharedString>, name: impl Into<SharedString>) -> Self {
        let name_s: SharedString = name.into();
        let initials = SharedString::from(derive_peer_initials(name_s.as_ref()));
        Self {
            id: id.into(),
            name: name_s,
            initials,
            is_agent: false,
            activity: PresenceActivity::Online,
            detail: None,
            color_slot: 0,
        }
    }

    pub fn agent(id: impl Into<SharedString>, name: impl Into<SharedString>) -> Self {
        let name_s: SharedString = name.into();
        let initials = SharedString::from(derive_peer_initials(name_s.as_ref()));
        Self {
            id: id.into(),
            name: name_s,
            initials,
            is_agent: true,
            activity: PresenceActivity::ExecutingTool,
            detail: None,
            color_slot: 1,
        }
    }

    pub fn initials(mut self, initials: impl Into<SharedString>) -> Self {
        self.initials = initials.into();
        self
    }

    pub fn activity(mut self, activity: PresenceActivity) -> Self {
        self.activity = activity;
        self
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn color_slot(mut self, slot: usize) -> Self {
        self.color_slot = slot;
        self
    }
}

/// Derive up to 2 uppercase ASCII/Unicode initials from a display name or agent handle.
pub fn derive_peer_initials(name: &str) -> String {
    let cleaned = name.trim().trim_start_matches('@');
    if cleaned.is_empty() {
        return "?".to_string();
    }
    let parts: Vec<&str> = cleaned
        .split(|c: char| c.is_whitespace() || c == '-' || c == '_' || c == '.')
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() >= 2 {
        let mut out = String::with_capacity(2);
        if let Some(c1) = parts[0].chars().next() {
            for u in c1.to_uppercase() {
                out.push(u);
            }
        }
        if let Some(c2) = parts[1].chars().next() {
            for u in c2.to_uppercase() {
                out.push(u);
            }
        }
        out
    } else {
        cleaned
            .chars()
            .take(2)
            .flat_map(char::to_uppercase)
            .collect()
    }
}

/// Partition `peers` into `(visible_slice, overflow_count)` for a given `max_visible` cap.
pub fn partition_presence_peers(
    peers: &[PresencePeer],
    max_visible: usize,
) -> (&[PresencePeer], usize) {
    let cap = max_visible.max(1);
    if peers.len() <= cap {
        (peers, 0)
    } else {
        (&peers[..cap], peers.len() - cap)
    }
}

/// Avatar diameter presets for [`PresenceAvatarStack`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AvatarStackSize {
    Sm,
    #[default]
    Md,
    Lg,
}

impl AvatarStackSize {
    pub fn metrics(self) -> (Pixels, Pixels, Pixels, Pixels) {
        match self {
            Self::Sm => (px(24.0), px(6.0), px(7.0), px(10.0)),
            Self::Md => (px(30.0), px(7.0), px(8.5), px(11.0)),
            Self::Lg => (px(36.0), px(9.0), px(10.0), px(12.0)),
        }
    }
}

/// Overlapping multiplayer & subagent avatar stack with live activity rings and roster popover.
#[derive(IntoElement)]
pub struct PresenceAvatarStack {
    pub(super) id: ElementId,
    pub(super) peers: Vec<PresencePeer>,
    pub(super) max_visible: usize,
    pub(super) size: AvatarStackSize,
    pub(super) show_roster_popover: bool,
    pub(super) roster_title: SharedString,
    pub(super) on_select_peer: Option<Arc<dyn Fn(usize, &mut Window, &mut App) + 'static>>,
}

impl PresenceAvatarStack {
    pub fn new(id: impl Into<ElementId>, peers: impl IntoIterator<Item = PresencePeer>) -> Self {
        Self {
            id: id.into(),
            peers: peers.into_iter().collect(),
            max_visible: 4,
            size: AvatarStackSize::Md,
            show_roster_popover: true,
            roster_title: SharedString::new_static("Active Session Roster"),
            on_select_peer: None,
        }
    }

    pub fn max_visible(mut self, max: usize) -> Self {
        self.max_visible = max.max(1);
        self
    }

    pub fn size(mut self, size: AvatarStackSize) -> Self {
        self.size = size;
        self
    }

    pub fn show_roster_popover(mut self, show: bool) -> Self {
        self.show_roster_popover = show;
        self
    }

    pub fn roster_title(mut self, title: impl Into<SharedString>) -> Self {
        self.roster_title = title.into();
        self
    }

    pub fn on_select_peer(
        mut self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select_peer = Some(Arc::new(handler));
        self
    }
}
