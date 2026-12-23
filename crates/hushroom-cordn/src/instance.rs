//! Deployments of the Cordn protocol.
//!
//! Cordn names no servers of its own. A deployment, here an *instance*, brings
//! them: the coordinators a new account starts with, the relays profiles and
//! multi-device tips are found on, the media and call servers, and the web app
//! whose links it shares. [`HUSHROOM`] is the instance Hushroom ships with; another
//! deployment is another [`InstanceProfile`], not another build of the
//! protocol.

/// A coordinator an instance offers to new accounts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DefaultCoordinator {
    pub pubkey: &'static str,
    pub label: &'static str,
    pub relays: &'static [&'static str],
}

/// A community room the instance offers an account with no chats yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StarterGroup {
    pub name: &'static str,
    pub description: &'static str,
    /// The room's `cordn1` invite code, `?m=` name and icon included.
    pub link: &'static str,
}

/// What one deployment of Cordn supplies. Every list seeds a setting the
/// person can change afterwards; none of it is part of the wire protocol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InstanceProfile {
    pub name: &'static str,
    /// The coordinators a new account starts with. The first is its default.
    pub coordinators: &'static [DefaultCoordinator],
    /// The web site share links open in, ending in `/`. Links are written in
    /// the reference web client's path form under it (`<site>chat/cordn1...`).
    pub web_origin: &'static str,
    /// The group a new account is invited to.
    pub welcome_group_link: &'static str,
    /// The community rooms an account with no chats yet is offered.
    pub starter_groups: &'static [StarterGroup],
    /// Relays tried for a coordinator the account has no relays for.
    pub coordinator_fallback_relays: &'static [&'static str],
    /// Where profiles and relay lists are looked up.
    pub profile_relays: &'static [&'static str],
    /// Where people are searched for by name.
    pub search_relays: &'static [&'static str],
    /// Blossom servers media is uploaded to.
    pub blossom_servers: &'static [&'static str],
    /// Relays the multi-device tip is published to.
    pub tip_relays: &'static [&'static str],
    /// The call token service new calls start on.
    pub call_service: &'static str,
    /// The call token services offered in settings.
    pub call_servers: &'static [&'static str],
}

impl InstanceProfile {
    /// The coordinator a new account uses unless it picks another.
    pub fn default_coordinator(&self) -> &DefaultCoordinator {
        &self.coordinators[0]
    }

    /// This instance's name for one of its own coordinators.
    pub fn coordinator_label(&self, pubkey: &str) -> Option<&'static str> {
        let pubkey = pubkey.trim().to_ascii_lowercase();
        self.coordinators
            .iter()
            .find(|coordinator| coordinator.pubkey == pubkey)
            .map(|coordinator| coordinator.label)
    }
}

/// The site the links Hushroom makes are written on, until Hushroom has a
/// web client of its own: cordn.net, the reference web client.
///
/// Moving to a site of Hushroom's own takes three changes: this constant,
/// `welcome_group_link` below (a test holds it to this prefix), and an
/// invite link style that writes this site. A copied web link is
/// re-presented in the person's chosen style (`links::restyle_group_link`),
/// whose web style writes `links::CORDN_WEB_SITE`, so this constant alone
/// changes only the link shown under the raw style. Links already shared
/// keep working, since every known site is read.
pub const HUSHROOM_WEB_ORIGIN: &str = "https://cordn.net/";

/// The `cordn1` invite code of The Hushroom, the group a new account is
/// invited to and the first starter room: written once so the welcome
/// link and the starter list can never name different rooms.
macro_rules! hushroom_group_invite {
    () => {
        "cordn1qgwhwumn8ghj7cm0wfjxutnhd9ex2tngd9mx2arpd34jummjvuqjqnksxlc6lcxalact8vlc64hh9x3gsd0p6kqn36f2yg984acj0l4sqqjxyve5v3jrsd3594jnxdp4956rvcec943rwvm994jngve5v5enwdp4xqmxgtqxcsp?m=eyJuYW1lIjoiVGhlIEh1c2hyb29tIiwiaWNvbiI6IkgifQ"
    };
}

/// Hushroom's Cordn instance: what a new Hushroom account starts with. The values
/// began as the Staircase app's defaults (`AppEnvironment.kt` and
/// `StaircaseDefaults` upstream), so the two clients meet on the same
/// coordinators. Its links are written on [`HUSHROOM_WEB_ORIGIN`].
pub const HUSHROOM: InstanceProfile = InstanceProfile {
    name: "Hushroom",
    coordinators: &[
        DefaultCoordinator {
            pubkey: "40e03e4d9527cc3789c8eb024764db2cccc9210cfdae8981735561f13ceb16e1",
            label: "cordn.feeds.relay.tools",
            relays: &["wss://cordn.feeds.relay.tools"],
        },
        DefaultCoordinator {
            pubkey: "92753cbe63e943d0c4a0c61d745437892af6e98f179ce04a7a863aad4e00b1a5",
            label: "cordn.net",
            relays: &["wss://relay.contextvm.org", "wss://relay.primal.net"],
        },
        DefaultCoordinator {
            pubkey: "0793071434b48910dcf38bfafb74ba60e9ccabf5aed81b456751fcba75ef603f",
            label: "Newlay Coordinator",
            relays: &["wss://newlay.relay.tools"],
        },
        DefaultCoordinator {
            pubkey: "4ed037f1afe0ddff70b3b3f8d56f729a28835e1d58138e92a220a7af7127feb0",
            label: "cordn.wire.hivetalk.org",
            relays: &["wss://cordn.wire.hivetalk.org"],
        },
    ],
    web_origin: HUSHROOM_WEB_ORIGIN,
    // The group's own name, carried in `m=`, is the one its admins gave it.
    welcome_group_link: concat!("https://cordn.net/chat/", hushroom_group_invite!()),
    starter_groups: &[
        StarterGroup {
            name: "The Hushroom",
            description: "The community room of the Hushroom instance.",
            link: hushroom_group_invite!(),
        },
        StarterGroup {
            name: "Cordn",
            description: "The community room of the Cordn project.",
            link: "cordn1qgvhwumn8ghj7un9d3shjtnrdah8getcw3mx6tn0wfnsy9nhwden5te0wfjkccte9ec8y6tdv9kzumn9wspp6amnwvaz7tmrdaexgm3wvejk2ern9eex2mrp0yh8gmm0d3eszgyjw57tuclfg0gvfgxxr469gduf9tmwnrchnnsy575x82k5uq9355qzgdpcv4snqvehxuknscf3xqkngvecxvknjvfj8ykkzwfj8p3k2ct9xqerxvshng3mp?m=eyJuYW1lIjoiQ29yZG4ifQ",
        },
    ],
    coordinator_fallback_relays: &["wss://nos.lol"],
    profile_relays: &[
        "wss://relay.primal.net",
        "wss://purplepag.es",
        "wss://nos.lol",
    ],
    search_relays: &["wss://search.brainstorm.world"],
    blossom_servers: &[
        "https://cordn.feeds.relay.tools/",
        "https://newlay.relay.tools/",
        "https://nostr.download/",
    ],
    tip_relays: &[
        "wss://newlay.relay.tools",
        "wss://relay.nostr.net",
        "wss://relay.primal.net",
    ],
    call_service: "https://hushwire.exe.xyz",
    // Calls advertise their service in the announcement, so any instance's
    // calls interoperate: this list only decides where this person's own
    // calls start.
    call_servers: &[
        "https://hushwire.exe.xyz",
        "https://hushwire.hivetalk.org",
        "https://hushwire-dev.exe.xyz",
    ],
};

const _: () = assert!(!HUSHROOM.coordinators.is_empty());

/// The instance this build is a client of.
pub fn active() -> &'static InstanceProfile {
    &HUSHROOM
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_instance_names_its_own_coordinators_and_no_others() {
        let instance = active();
        let default = instance.default_coordinator();
        assert_eq!(
            instance.coordinator_label(default.pubkey),
            Some(default.label)
        );
        assert_eq!(
            instance.coordinator_label(&format!("  {}  ", default.pubkey.to_ascii_uppercase())),
            Some(default.label)
        );
        assert_eq!(instance.coordinator_label(&"0".repeat(64)), None);
        assert!(!instance.profile_relays.contains(&"wss://relay.damus.io"));
        assert!(
            !instance
                .coordinator_fallback_relays
                .contains(&"wss://relay.damus.io")
        );
        assert!(instance.call_servers.contains(&instance.call_service));
        assert!(instance.welcome_group_link.starts_with(instance.web_origin));
    }

    /// The starter rooms are the community rooms cordn.net offers a new
    /// account: each link must parse as the group it names.
    #[test]
    fn the_starter_rooms_are_the_named_communities() {
        use crate::links::{self, CordnLink};

        let starter_gid = |link: &str| match links::parse(link).link {
            Some(CordnLink::Group { reference, .. }) => reference.gid,
            other => panic!("not a group link: {other:?}"),
        };
        let instance = active();
        assert_eq!(instance.starter_groups.len(), 2);
        assert_eq!(instance.starter_groups[0].name, "The Hushroom");
        assert_eq!(
            starter_gid(instance.starter_groups[0].link),
            "b34dd864-e345-46c8-b73e-e434e374506d"
        );
        // The welcome link is the first starter room's, on the web.
        assert_eq!(
            instance.welcome_group_link,
            format!(
                "{}chat/{}",
                instance.web_origin, instance.starter_groups[0].link
            )
        );
        assert_eq!(instance.starter_groups[1].name, "Cordn");
        assert_eq!(
            starter_gid(instance.starter_groups[1].link),
            "48ea0377-8a10-4383-9129-a928ceae0232"
        );
    }

    /// A new account's seeded coordinators cover both starter rooms: each
    /// link's coordinator resolves to one of them, and The Hushroom's link
    /// carries exactly the relays its coordinator is configured with. The
    /// constructor returns before any networking, so `RealRelays` needs no
    /// relay here.
    #[test]
    fn a_new_account_starts_with_both_starter_rooms_coordinators() {
        use crate::links::{self, CordnLink};
        use crate::runtime::{AccountRuntime, TransportOverride};

        let dir = tempfile::tempdir().unwrap();
        let runtime =
            AccountRuntime::create_identity(dir.path(), None, TransportOverride::RealRelays)
                .unwrap();
        let coordinators = runtime.store_coordinators().unwrap();
        assert_eq!(coordinators.len(), 4);
        assert_eq!(
            runtime.default_coordinator_pubkey().unwrap(),
            "40e03e4d9527cc3789c8eb024764db2cccc9210cfdae8981735561f13ceb16e1"
        );
        for starter in active().starter_groups {
            let Some(CordnLink::Group { reference, .. }) = links::parse(starter.link).link else {
                panic!("invalid starter link: {}", starter.name);
            };
            let coordinator = coordinators
                .iter()
                .find(|c| Some(c.pubkey.as_str()) == reference.coordinator_pubkey.as_deref())
                .expect("starter room's coordinator must be seeded");
            // The Hushroom's link hints are exactly its coordinator's
            // relays; the Cordn room's link carries hints beyond its
            // coordinator's own list, so only the key is checked there.
            if starter.name == "The Hushroom" {
                assert_eq!(
                    reference.relays, coordinator.relays,
                    "relay hints for {}",
                    starter.name
                );
            }
        }
    }
}
