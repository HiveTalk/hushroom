//! Upstream Staircase & Cordn network defaults (from `AppEnvironment.kt` & `StaircaseDefaults`).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DefaultCoordinator {
    pub pubkey: &'static str,
    pub label: &'static str,
    pub relays: &'static [&'static str],
}

pub const DEFAULT_COORDINATOR: &str =
    "40e03e4d9527cc3789c8eb024764db2cccc9210cfdae8981735561f13ceb16e1";

pub const DEFAULT_COORDINATOR_LABEL: &str = "cordn.feeds.relay.tools";

pub const DEFAULT_COORDINATOR_RELAYS: &[&str] = &["wss://cordn.feeds.relay.tools"];

pub const EXTRA_COORDINATORS: &[DefaultCoordinator] = &[
    DefaultCoordinator {
        pubkey: "92753cbe63e943d0c4a0c61d745437892af6e98f179ce04a7a863aad4e00b1a5",
        label: "cordn.net",
        relays: &[
            "wss://relay.contextvm.org",
            "wss://relay2.contextvm.org",
            "wss://relay.primal.net",
        ],
    },
    DefaultCoordinator {
        pubkey: "0793071434b48910dcf38bfafb74ba60e9ccabf5aed81b456751fcba75ef603f",
        label: "Newlay Coordinator",
        relays: &["wss://newlay.relay.tools"],
    },
];

pub const WEB_ORIGIN: &str = "https://staircase.chat/app/";

/// `cordn-web` deployment hosted on cordn.net; consumes the same `#cordn1...`
/// fragment links as the staircase.chat origin.
pub const CORDN_WEB_ORIGIN: &str = "https://cordn.net/app/";

/// Default welcome group share link shown to new Staircase users.
pub const DEFAULT_GROUP_LINK: &str = "https://staircase.chat/app/#cordn1qgwhwumn8ghj7cm0wfjxutnxv4jkguewwfjkccte9e6x7mmvwvqjqs8q8exe2f7vx7yu36czgajdktxveysseldw3xqhx4tp7y7wk9hpqqjrjvtxxcmk2ce395ckvepe956rgdps943rvcnr94nrgdnp8qer2vesvy6k2jv4wzt?m=eyJuYW1lIjoiV2VsY29tZSBDb3JkbiBTdGFpcmNhc2UifQ";

pub const DEFAULT_PROFILE_RELAYS: &[&str] = &[
    "wss://relay.primal.net",
    "wss://purplepag.es",
    "wss://relay.damus.io",
    "wss://nos.lol",
];

pub const DEFAULT_SEARCH_RELAYS: &[&str] = &["wss://search.brainstorm.world"];

pub const DEFAULT_BLOSSOM_SERVERS: &[&str] = &[
    "https://cordn.feeds.relay.tools/",
    "https://newlay.relay.tools/",
    "https://nostr.download/",
];

pub fn all_default_coordinators() -> Vec<DefaultCoordinator> {
    let mut out = Vec::with_capacity(1 + EXTRA_COORDINATORS.len());
    out.push(DefaultCoordinator {
        pubkey: DEFAULT_COORDINATOR,
        label: DEFAULT_COORDINATOR_LABEL,
        relays: DEFAULT_COORDINATOR_RELAYS,
    });
    out.extend_from_slice(EXTRA_COORDINATORS);
    out
}

pub fn coordinator_label_for(pubkey: &str) -> Option<&'static str> {
    let pk = pubkey.trim().to_ascii_lowercase();
    if pk == DEFAULT_COORDINATOR {
        return Some(DEFAULT_COORDINATOR_LABEL);
    }
    EXTRA_COORDINATORS
        .iter()
        .find(|c| c.pubkey == pk)
        .map(|c| c.label)
}
