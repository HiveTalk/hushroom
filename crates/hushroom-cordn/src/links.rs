//! Cordn link parser and builder (`cordn1`, `nprofile1`, `npub1`, `https://cordn.net/...`).
//!
//! Links Hushroom makes hang off its instance's web site
//! ([`instance::InstanceProfile::web_origin`]) in the path form the reference
//! web client writes: `<site>chat/cordn1...`. Hushroom no longer writes
//! Staircase's links (staircase.chat has diverged from the Cordn spec), but
//! links from any known site, Staircase's `#`-fragment form under `/app/`
//! included, are still read.

pub use crate::group_ref::GroupRef;
use crate::instance;
use crate::md::decode_connection_string;
use crate::nostr::bech32;
use crate::nostr::keys;
use crate::nostr::nip19::{Naddr, Nprofile, parse_pubkey_or_nprofile};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD as B64_STD, URL_SAFE_NO_PAD as B64_URL};
use serde_json::Value;

/// Where the reference web client is served. It routes by path
/// (`/chat/cordn1...`, `/chat/coordinators?c=...`) from the site's root, where
/// Staircase's routes hang off a fragment under `/app/`. There is no `/app`
/// page on it: `https://cordn.net/app/` answers 404 (seen on 2026-12-08).
pub const CORDN_WEB_SITE: &str = "https://cordn.net/";

/// Hushroom's own site. Its `/chat/...` pages try the desktop app first and
/// fall back to the reference web client, so a link written here opens
/// Hushroom when it is installed and cordn.net's web app when it is not.
pub const HIVETALK_WEB_SITE: &str = "https://hush.hivetalk.org/";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShareMetadata {
    pub name: Option<String>,
    pub icon: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroupTarget {
    Chat,
    Info,
    Message(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppPageKind {
    Home,
    About,
    Chats,
    News,
    Settings,
    MultiDevice,
    KeyPackages,
    Coordinators,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CordnLink {
    Group {
        reference: GroupRef,
        metadata: Option<ShareMetadata>,
        target: GroupTarget,
    },
    Coordinator {
        pubkey: String,
        relays: Vec<String>,
        label: Option<String>,
        color: Option<String>,
        is_default: bool,
    },
    Profile {
        pubkey: Option<String>,
        nip05: Option<String>,
        relays: Vec<String>,
        coordinator: Option<CoordinatorSummary>,
    },
    Identity {
        pubkey: String,
        relays: Vec<String>,
    },
    CreateGroup {
        coordinator_pubkey: Option<String>,
    },
    ShareText {
        title: Option<String>,
        text: Option<String>,
        url: Option<String>,
    },
    AppPage {
        page: AppPageKind,
        path: String,
        origin: String,
    },
    Connection {
        naddr: Naddr,
        ephemeral_private_key_hex: String,
        connection_string: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoordinatorSummary {
    pub pubkey: String,
    pub relays: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseOutcome {
    pub link: Option<CordnLink>,
    pub error: Option<String>,
    pub dissection: Vec<(String, String)>,
}

const KNOWN_HOSTS: &[&str] = &[
    "cordn.net",
    "www.cordn.net",
    "cordn.relay.tools",
    "staircase.chat",
    "www.staircase.chat",
    "mycelium.social",
    "www.mycelium.social",
    "hush.hivetalk.org",
];

fn is_known_host(host: &str) -> bool {
    KNOWN_HOSTS.contains(&host.to_ascii_lowercase().as_str())
}

fn is_staircase_host(host: &str) -> bool {
    matches!(
        host.to_ascii_lowercase().as_str(),
        "staircase.chat" | "www.staircase.chat"
    )
}

pub fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        let safe = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~');
        if safe {
            out.push(b as char);
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            )
        {
            out.push(((h << 4) | l) as u8);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn decode_query_value(s: &str) -> String {
    percent_decode(&s.replace('+', " "))
}

fn parse_query(qs: &str) -> Vec<(String, String)> {
    if qs.is_empty() {
        return Vec::new();
    }
    qs.split('&')
        .filter(|p| !p.is_empty())
        .map(|part| {
            if let Some((k, v)) = part.split_once('=') {
                (decode_query_value(k), decode_query_value(v))
            } else {
                (decode_query_value(part), String::new())
            }
        })
        .collect()
}

fn encode_share_metadata(name: Option<&str>, icon: Option<&str>) -> Option<String> {
    let clean_name = name.map(str::trim).filter(|s| !s.is_empty());
    let clean_icon = icon.map(str::trim).filter(|s| !s.is_empty());
    if clean_name.is_none() && clean_icon.is_none() {
        return None;
    }
    let mut json_text = String::from("{");
    let mut first = true;
    if let Some(n) = clean_name {
        json_text.push_str("\"name\":");
        crate::nostr::event::append_json_string(&mut json_text, n);
        first = false;
    }
    if let Some(i) = clean_icon {
        if !first {
            json_text.push(',');
        }
        json_text.push_str("\"icon\":");
        crate::nostr::event::append_json_string(&mut json_text, i);
    }
    json_text.push('}');
    Some(B64_URL.encode(json_text.as_bytes()))
}

fn decode_share_metadata(encoded: &str) -> Option<ShareMetadata> {
    let clean = encoded.trim();
    if clean.is_empty() {
        return None;
    }
    let normalized = clean.replace('-', "+").replace('_', "/");
    let padded_len = normalized.len().div_ceil(4) * 4;
    let mut padded = normalized;
    while padded.len() < padded_len {
        padded.push('=');
    }
    let bytes = B64_STD
        .decode(padded.as_bytes())
        .or_else(|_| B64_URL.decode(clean.as_bytes()))
        .ok()?;
    let val: Value = serde_json::from_slice(&bytes).ok()?;
    let obj = val.as_object()?;
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let icon = obj
        .get("icon")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if name.is_none() && icon.is_none() {
        None
    } else {
        Some(ShareMetadata { name, icon })
    }
}

pub fn group_code(reference: &GroupRef, name: Option<&str>, icon: Option<&str>) -> Option<String> {
    let encoded = reference.encode()?;
    match encode_share_metadata(name, icon) {
        Some(m) => Some(format!("{encoded}?m={m}")),
        None => Some(encoded),
    }
}

/// A group's web invite on the instance's site: `<site>chat/cordn1...?m=...`.
pub fn group_share(reference: &GroupRef, name: Option<&str>, icon: Option<&str>) -> Option<String> {
    group_code(reference, name, icon)
        .map(|code| format!("{}chat/{code}", instance::active().web_origin))
}

/// How a group invite is presented when copied or shared: a web link on
/// cordn.net, hush.hivetalk.org or another `cordn-web` deployment, or the
/// bare `cordn1...` code.
///
/// The `cordn1` payload is invariant across styles - web links are just the
/// code behind a host prefix - so any invite can be restyled losslessly.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InviteLinkStyle {
    /// Bare `cordn1...` code, no web prefix.
    Raw,
    /// `https://cordn.net/chat/cordn1...`. A setting saved as the
    /// staircase.chat style, which Hushroom no longer offers since that site
    /// diverged from the Cordn spec, reads as this one.
    #[serde(alias = "staircase_web")]
    CordnWeb,
    /// `https://hush.hivetalk.org/chat/cordn1...`: Hushroom's own site,
    /// which opens the app when it is installed and cordn.net's web client
    /// when it is not.
    ///
    /// The default: a link anyone can open in a browser before they have a
    /// client, which a bare code cannot do — and one that offers the
    /// installed app first where cordn.net only offers itself.
    #[default]
    HiveTalk,
    /// Operator-supplied `cordn-web` deployment prefix.
    Custom,
}

impl InviteLinkStyle {
    pub const ALL: [Self; 4] = [Self::Raw, Self::CordnWeb, Self::HiveTalk, Self::Custom];

    pub fn label(self) -> &'static str {
        match self {
            Self::Raw => "Raw cordn1 code",
            Self::CordnWeb => "cordn.net",
            Self::HiveTalk => "hush.hivetalk.org",
            Self::Custom => "Custom",
        }
    }
}

/// Normalizes an operator-supplied web origin into a link prefix: trims,
/// prepends `https://` when the scheme is missing, and appends the trailing
/// slash the `#cordn1...` fragment hangs off. Empty input yields nothing.
pub fn normalize_custom_origin(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_owned()
    } else {
        format!("https://{trimmed}")
    };
    Some(if with_scheme.ends_with('/') {
        with_scheme
    } else {
        format!("{with_scheme}/")
    })
}

/// Extracts the invariant `cordn1...` payload (with any `?m=` metadata suffix)
/// from a bare code or a `#`-fragment web invite.
pub fn extract_group_code(link: &str) -> Option<String> {
    let trimmed = link.trim();
    if trimmed.starts_with("cordn1") {
        return Some(trimmed.to_owned());
    }
    if let Some((_, fragment)) = trimmed.split_once('#') {
        return fragment.starts_with("cordn1").then(|| fragment.to_owned());
    }
    // the reference web client's own form, `<site>/chat/cordn1...?m=...`
    let (_, tail) = trimmed.split_once("/chat/")?;
    let code = tail.split('?').next().unwrap_or(tail);
    (code.starts_with("cordn1") && !code.contains('/')).then(|| tail.to_owned())
}

/// Re-presents an existing group invite in the given style. Links whose payload
/// cannot be extracted are returned unchanged. `Custom` uses
/// `custom_origin` when it normalizes, and degrades to the raw code otherwise.
/// Each web style is written as its own site opens it: a custom prefix with
/// the code as the fragment, cordn.net with it in the path.
pub fn restyle_group_link(
    link: &str,
    style: InviteLinkStyle,
    custom_origin: Option<&str>,
) -> String {
    let Some(code) = extract_group_code(link) else {
        return link.to_owned();
    };
    match style {
        InviteLinkStyle::Raw => code,
        InviteLinkStyle::CordnWeb => format!("{CORDN_WEB_SITE}chat/{code}"),
        InviteLinkStyle::HiveTalk => format!("{HIVETALK_WEB_SITE}chat/{code}"),
        InviteLinkStyle::Custom => match custom_origin.and_then(normalize_custom_origin) {
            Some(origin) => format!("{origin}#{code}"),
            None => code,
        },
    }
}

/// Re-presents a coordinator link made by [`coordinator_invite`] in the given
/// style, as that style's site opens one: cordn.net's as `/chat/coordinators?c=<nprofile>`, the form its own share
/// button writes, which carries no label; a custom prefix the same way, since
/// such a prefix names a deployment of that web client. Where the style has
/// no web address (`Raw`, or `Custom` with nothing usable) it is the
/// coordinator's `nprofile1...` alone. Anything else is returned unchanged.
pub fn restyle_coordinator_link(
    link: &str,
    style: InviteLinkStyle,
    custom_origin: Option<&str>,
) -> String {
    const ROUTE: &str = "chat/coordinators?c=";
    let Some((_, rest)) = link.split_once(ROUTE) else {
        return link.to_owned();
    };
    let reference = rest.split('&').next().unwrap_or(rest);
    match style {
        InviteLinkStyle::Raw => reference.to_owned(),
        InviteLinkStyle::CordnWeb => format!("{CORDN_WEB_SITE}{ROUTE}{reference}"),
        InviteLinkStyle::HiveTalk => format!("{HIVETALK_WEB_SITE}{ROUTE}{reference}"),
        InviteLinkStyle::Custom => match custom_origin.and_then(normalize_custom_origin) {
            Some(origin) => format!("{origin}{ROUTE}{reference}"),
            None => reference.to_owned(),
        },
    }
}

pub fn message_share(reference: &GroupRef, event_id: &str) -> Option<String> {
    let encoded = reference.encode()?;
    Some(format!(
        "{}chat/{encoded}/e/{}",
        instance::active().web_origin,
        percent_encode(event_id.trim())
    ))
}

pub fn coordinator_invite(
    pubkey_hex: &str,
    relays: &[String],
    label: Option<&str>,
) -> Option<String> {
    let nprof = Nprofile {
        pubkey_hex: pubkey_hex.trim().to_ascii_lowercase(),
        relays: relays.to_vec(),
    }
    .encode()?;
    let mut url = format!(
        "{}chat/coordinators?c={nprof}",
        instance::active().web_origin
    );
    if let Some(l) = label.map(str::trim).filter(|s| !s.is_empty()) {
        url.push_str("&label=");
        url.push_str(&percent_encode(l));
    }
    Some(url)
}

pub fn profile_link(pubkey_hex: &str, coordinator: Option<&Nprofile>) -> Option<String> {
    let npub = bech32::encode_npub(pubkey_hex)?;
    let mut url = format!("{}p/{npub}", instance::active().web_origin);
    if let Some(c) = coordinator.and_then(Nprofile::encode) {
        url.push_str("?c=");
        url.push_str(&c);
    }
    Some(url)
}

fn error_outcome(msg: impl Into<String>) -> ParseOutcome {
    let m = msg.into();
    ParseOutcome {
        link: None,
        error: Some(m.clone()),
        dissection: vec![("Type".into(), "Invalid".into()), ("Reason".into(), m)],
    }
}

fn nothing() -> ParseOutcome {
    ParseOutcome {
        link: None,
        error: None,
        dissection: Vec::new(),
    }
}

fn split_path_query(input: &str) -> (&str, Vec<(String, String)>) {
    if let Some((path, q)) = input.split_once('?') {
        (path, parse_query(q))
    } else {
        (input, Vec::new())
    }
}

fn query_get<'a>(params: &'a [(String, String)], key: &str) -> Option<&'a str> {
    params
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

fn dissect_group(
    r: &GroupRef,
    meta: &Option<ShareMetadata>,
    target: &GroupTarget,
) -> Vec<(String, String)> {
    let mut d = Vec::new();
    match target {
        GroupTarget::Chat => d.push(("Type".into(), "Group link".into())),
        GroupTarget::Info => d.push(("Type".into(), "Group info link".into())),
        GroupTarget::Message(ev) => {
            d.push(("Type".into(), "Message link".into()));
            d.push(("Message".into(), ev.clone()));
        }
    }
    d.push(("Group id".into(), r.gid.clone()));
    if let Some(c) = &r.coordinator_pubkey {
        d.push(("Coordinator".into(), c.clone()));
    }
    for rel in &r.relays {
        d.push(("Relay".into(), rel.clone()));
    }
    if let Some(m) = meta {
        if let Some(name) = &m.name {
            d.push(("Name".into(), name.clone()));
        }
        if let Some(icon) = &m.icon {
            d.push(("Icon".into(), icon.clone()));
        }
    }
    d
}

fn strip_scheme_prefix<'a>(input: &'a str, scheme: &str) -> Option<&'a str> {
    let len = scheme.len();
    input
        .get(..len)
        .is_some_and(|p| p.eq_ignore_ascii_case(scheme))
        .then(|| &input[len..])
}

fn looks_like_checksummed_cordn(seg: &str) -> bool {
    let s = strip_scheme_prefix(seg, "nostr:")
        .or_else(|| strip_scheme_prefix(seg, "cordn://"))
        .or_else(|| strip_scheme_prefix(seg, "cordn:"))
        .or_else(|| strip_scheme_prefix(seg, "hushroom://"))
        .or_else(|| strip_scheme_prefix(seg, "hushroom:"))
        .unwrap_or(seg)
        .to_ascii_lowercase();
    s.starts_with("cordn1")
}

fn parse_group_segment(
    raw_seg: &str,
    params: &[(String, String)],
    allow_bare_gid: bool,
    target: GroupTarget,
) -> ParseOutcome {
    let seg = percent_decode(raw_seg);
    let metadata = match &target {
        GroupTarget::Message(_) => None,
        _ => query_get(params, "m").and_then(decode_share_metadata),
    };

    if looks_like_checksummed_cordn(&seg) {
        let Some(mut g) = GroupRef::decode(&seg) else {
            return error_outcome("Invalid cordn1 group reference");
        };
        if g.coordinator_pubkey.is_none()
            && let Some(c) = query_get(params, "c")
        {
            let Some((pk, rels)) = parse_pubkey_or_nprofile(c) else {
                return error_outcome("Invalid coordinator reference in ?c=");
            };
            g.coordinator_pubkey = Some(pk);
            if g.relays.is_empty() {
                g.relays = rels;
            }
        }
        let d = dissect_group(&g, &metadata, &target);
        return ParseOutcome {
            link: Some(CordnLink::Group {
                reference: g,
                metadata,
                target,
            }),
            error: None,
            dissection: d,
        };
    }

    if !allow_bare_gid || seg.is_empty() {
        return nothing();
    }

    let (coordinator_pubkey, relays) = if let Some(c) = query_get(params, "c") {
        let Some((pk, rels)) = parse_pubkey_or_nprofile(c) else {
            return error_outcome("Invalid coordinator reference in ?c=");
        };
        (Some(pk), rels)
    } else {
        (None, Vec::new())
    };
    let reference = GroupRef::new(seg, coordinator_pubkey, relays);
    let d = dissect_group(&reference, &metadata, &target);
    ParseOutcome {
        link: Some(CordnLink::Group {
            reference,
            metadata,
            target,
        }),
        error: None,
        dissection: d,
    }
}

fn dissect_coord(
    pubkey: &str,
    relays: &[String],
    label: Option<&str>,
    host: Option<&str>,
) -> Vec<(String, String)> {
    let mut d = vec![("Type".into(), "Coordinator invite".into())];
    if let Some(h) = host {
        d.push(("Host".into(), h.to_string()));
    }
    d.push(("Pubkey (hex)".into(), pubkey.to_string()));
    if let Some(l) = label {
        d.push(("Label".into(), l.to_string()));
    }
    for r in relays {
        d.push(("Relay".into(), r.clone()));
    }
    d
}

fn parse_route(
    path: &str,
    params: &[(String, String)],
    trusted_host: bool,
    host_name: Option<&str>,
    origin: &str,
) -> ParseOutcome {
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();

    if segments.is_empty() {
        if !trusted_host {
            return nothing();
        }
        return ParseOutcome {
            link: Some(CordnLink::AppPage {
                page: AppPageKind::Home,
                path: "/".into(),
                origin: origin.into(),
            }),
            error: None,
            dissection: vec![("Type".into(), "Home page".into())],
        };
    }

    match segments.as_slice() {
        ["why"] if trusted_host => ParseOutcome {
            link: Some(CordnLink::AppPage {
                page: AppPageKind::About,
                path: "/why".into(),
                origin: origin.into(),
            }),
            error: None,
            dissection: vec![("Type".into(), "About page".into())],
        },
        ["p", who] => {
            let decoded_who = percent_decode(who);
            if let Some((pk, relays)) = parse_pubkey_or_nprofile(&decoded_who) {
                let coordinator = if let Some(c) = query_get(params, "c") {
                    let Some((cpk, crels)) = parse_pubkey_or_nprofile(c) else {
                        return error_outcome("Invalid coordinator reference in ?c=");
                    };
                    Some(CoordinatorSummary {
                        pubkey: cpk,
                        relays: crels,
                    })
                } else {
                    None
                };
                return ParseOutcome {
                    link: Some(CordnLink::Profile {
                        pubkey: Some(pk.clone()),
                        nip05: None,
                        relays,
                        coordinator,
                    }),
                    error: None,
                    dissection: vec![
                        ("Type".into(), "Profile link".into()),
                        ("Pubkey (hex)".into(), pk),
                    ],
                };
            }
            if trusted_host {
                let nip05 = if decoded_who.contains('@') {
                    decoded_who
                } else {
                    format!("{decoded_who}@cordn.net")
                };
                return ParseOutcome {
                    link: Some(CordnLink::Profile {
                        pubkey: None,
                        nip05: Some(nip05.clone()),
                        relays: Vec::new(),
                        coordinator: None,
                    }),
                    error: None,
                    dissection: vec![
                        ("Type".into(), "Profile link".into()),
                        ("NIP-05".into(), nip05),
                    ],
                };
            }
            if looks_like_bech32_key(&decoded_who) {
                return error_outcome("Invalid profile key");
            }
            nothing()
        }
        ["chat"] if trusted_host => ParseOutcome {
            link: Some(CordnLink::AppPage {
                page: AppPageKind::Chats,
                path: "/chat".into(),
                origin: origin.into(),
            }),
            error: None,
            dissection: vec![("Type".into(), "Chats page".into())],
        },
        ["chat", "news"] if trusted_host => ParseOutcome {
            link: Some(CordnLink::AppPage {
                page: AppPageKind::News,
                path: "/chat/news".into(),
                origin: origin.into(),
            }),
            error: None,
            dissection: vec![("Type".into(), "News page".into())],
        },
        ["chat", "config"] if trusted_host => ParseOutcome {
            link: Some(CordnLink::AppPage {
                page: AppPageKind::Settings,
                path: "/chat/config".into(),
                origin: origin.into(),
            }),
            error: None,
            dissection: vec![("Type".into(), "Settings page".into())],
        },
        ["chat", "config", "multi-device"] if trusted_host => ParseOutcome {
            link: Some(CordnLink::AppPage {
                page: AppPageKind::MultiDevice,
                path: "/chat/config/multi-device".into(),
                origin: origin.into(),
            }),
            error: None,
            dissection: vec![("Type".into(), "Multi-device page".into())],
        },
        ["chat", "config", "key-packages"] if trusted_host => ParseOutcome {
            link: Some(CordnLink::AppPage {
                page: AppPageKind::KeyPackages,
                path: "/chat/config/key-packages".into(),
                origin: origin.into(),
            }),
            error: None,
            dissection: vec![("Type".into(), "Key packages page".into())],
        },
        ["chat", "create-group"] if trusted_host => {
            let coord = query_get(params, "coordinator").and_then(bech32::normalize_pubkey);
            ParseOutcome {
                link: Some(CordnLink::CreateGroup {
                    coordinator_pubkey: coord,
                }),
                error: None,
                dissection: vec![("Type".into(), "Create group".into())],
            }
        }
        ["chat", "share"] if trusted_host => ParseOutcome {
            link: Some(CordnLink::ShareText {
                title: query_get(params, "title").map(str::to_string),
                text: query_get(params, "text").map(str::to_string),
                url: query_get(params, "url").map(str::to_string),
            }),
            error: None,
            dissection: vec![("Type".into(), "Share intent".into())],
        },
        ["chat", "coordinators"] => {
            if let Some(c) = query_get(params, "c") {
                let Some((pk, mut relays)) = parse_pubkey_or_nprofile(c) else {
                    return error_outcome("Invalid coordinator in ?c=");
                };
                if let Some(r_csv) = query_get(params, "r") {
                    for r in r_csv.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                        if !relays.contains(&r.to_string()) {
                            relays.push(r.to_string());
                        }
                    }
                }
                let label = query_get(params, "label").map(str::to_string);
                let color = query_get(params, "color").map(str::to_string);
                let is_default = query_get(params, "default") == Some("true");
                let d = dissect_coord(&pk, &relays, label.as_deref(), host_name);
                ParseOutcome {
                    link: Some(CordnLink::Coordinator {
                        pubkey: pk,
                        relays,
                        label,
                        color,
                        is_default,
                    }),
                    error: None,
                    dissection: d,
                }
            } else if trusted_host {
                ParseOutcome {
                    link: Some(CordnLink::AppPage {
                        page: AppPageKind::Coordinators,
                        path: "/chat/coordinators".into(),
                        origin: origin.into(),
                    }),
                    error: None,
                    dissection: vec![("Type".into(), "Coordinators page".into())],
                }
            } else {
                nothing()
            }
        }
        ["chat", "coordinators", who] => {
            let decoded = percent_decode(who);
            let Some((pk, relays)) = parse_pubkey_or_nprofile(&decoded) else {
                return error_outcome("Invalid coordinator key");
            };
            let d = dissect_coord(&pk, &relays, None, host_name);
            ParseOutcome {
                link: Some(CordnLink::Coordinator {
                    pubkey: pk,
                    relays,
                    label: None,
                    color: None,
                    is_default: false,
                }),
                error: None,
                dissection: d,
            }
        }
        ["chat", seg] => parse_group_segment(seg, params, trusted_host, GroupTarget::Chat),
        ["chat", seg, "info"] => parse_group_segment(seg, params, trusted_host, GroupTarget::Info),
        ["chat", seg, "e", ev] => {
            let decoded_ev = percent_decode(ev);
            parse_group_segment(seg, params, trusted_host, GroupTarget::Message(decoded_ev))
        }
        ["chat", _seg, _other, ..] if trusted_host => error_outcome("Unrecognized chat route"),
        _ => nothing(),
    }
}

/// The `cordn://`-family app schemes: what follows is a route under the
/// app's own root (`chat/...`, `p/...`), or a bare `cordn1` code. `origin`
/// is the scheme as written, kept for the dissection of app pages.
fn parse_app_scheme(rest: &str, origin: &str) -> ParseOutcome {
    let (path_part, params) = split_path_query(rest);
    if looks_like_checksummed_cordn(path_part) {
        return parse_group_segment(path_part, &params, false, GroupTarget::Chat);
    }
    parse_route(&format!("/{path_part}"), &params, true, None, origin)
}

fn looks_like_bech32_key(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower.starts_with("npub1")
        || lower.starts_with("nprofile1")
        || lower.starts_with("cordn1")
        || lower.starts_with("nsec1")
}

fn trim_candidate_token(candidate: &str) -> &str {
    let mut s = candidate
        .trim()
        .trim_matches(|c| matches!(c, '<' | '>' | '"' | '\'' | '`'));
    while let Some(first) = s.chars().next() {
        if matches!(first, '(' | '[' | '{') {
            s = &s[first.len_utf8()..];
        } else {
            break;
        }
    }
    while let Some(last) = s.chars().next_back() {
        let drop_it = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '*' | '_' | '~' | '`' => true,
            ')' => {
                s.chars().filter(|&c| c == '(').count() < s.chars().filter(|&c| c == ')').count()
            }
            ']' => {
                s.chars().filter(|&c| c == '[').count() < s.chars().filter(|&c| c == ']').count()
            }
            '}' => {
                s.chars().filter(|&c| c == '{').count() < s.chars().filter(|&c| c == '}').count()
            }
            _ => false,
        };
        if drop_it {
            s = &s[..s.len() - last.len_utf8()];
        } else {
            break;
        }
    }
    s
}

fn parse_single(candidate: &str) -> ParseOutcome {
    let trimmed = trim_candidate_token(candidate);
    if trimmed.is_empty() {
        return nothing();
    }

    if keys::looks_secret(trimmed) {
        return error_outcome("Refusing secret key (nsec) — never share a secret key as a link");
    }

    // Connection string (base64 JSON)
    if trimmed.len() >= 16
        && !trimmed.contains("://")
        && !trimmed.contains('/')
        && let Ok(conn) = decode_connection_string(trimmed)
    {
        return ParseOutcome {
            link: Some(CordnLink::Connection {
                naddr: conn.naddr.clone(),
                ephemeral_private_key_hex: conn.ephemeral_private_key_hex,
                connection_string: trimmed.to_string(),
            }),
            error: None,
            dissection: vec![
                ("Type".into(), "Device connection string".into()),
                ("Pubkey (hex)".into(), conn.naddr.pubkey_hex),
            ],
        };
    }

    // Scheme prefixes: nostr:, cordn:, cordn://, hushroom://, hushroom:
    // (case-insensitive). The `://` app schemes name the same routes
    // `cordn://` does, so a `hushroom://chat/...` link a site or the OS
    // hands over reads exactly like its cordn.net form.
    if let Some(rest) = strip_scheme_prefix(trimmed, "cordn://") {
        return parse_app_scheme(rest, "cordn://");
    }
    if let Some(rest) = strip_scheme_prefix(trimmed, "hushroom://") {
        return parse_app_scheme(rest, "hushroom://");
    }

    for scheme in ["cordn:", "hushroom:"] {
        if let Some(rest) = strip_scheme_prefix(trimmed, scheme) {
            let (path_part, params) = split_path_query(rest);
            if looks_like_checksummed_cordn(path_part) {
                return parse_group_segment(path_part, &params, false, GroupTarget::Chat);
            }
        }
    }

    if let Some(inner) = strip_scheme_prefix(trimmed, "nostr:") {
        let (main_part, params) = split_path_query(inner);
        if looks_like_checksummed_cordn(main_part) {
            return parse_group_segment(main_part, &params, false, GroupTarget::Chat);
        }
        if let Some((pk, relays)) = parse_pubkey_or_nprofile(main_part) {
            return ParseOutcome {
                link: Some(CordnLink::Identity { pubkey: pk, relays }),
                error: None,
                dissection: vec![("Type".into(), "Identity".into())],
            };
        }
        if looks_like_bech32_key(main_part) {
            return error_outcome("Invalid Nostr entity checksum");
        }
        return nothing();
    }

    // Direct bech32 / 64-hex / bare code (`cordn1...?m=...`)
    {
        let (main_part, params) = split_path_query(trimmed);
        if !main_part.contains('/') && !main_part.contains(':') {
            if looks_like_checksummed_cordn(main_part) {
                return parse_group_segment(main_part, &params, false, GroupTarget::Chat);
            }
            if let Some((pk, relays)) = parse_pubkey_or_nprofile(main_part) {
                return ParseOutcome {
                    link: Some(CordnLink::Identity { pubkey: pk, relays }),
                    error: None,
                    dissection: vec![("Type".into(), "Identity".into())],
                };
            }
            if looks_like_bech32_key(main_part) {
                return error_outcome("Invalid Nostr or Cordn identifier");
            }
        }
    }

    // Bare fragment `/chat/...` or `/p/...` or `cordn1...`
    if trimmed.starts_with('/') {
        let (path, params) = split_path_query(trimmed);
        return parse_route(path, &params, true, None, "");
    }

    // URL (with or without `https://` when starting with known host; case-insensitive scheme)
    let normalized_url = if let Some(rest) = strip_scheme_prefix(trimmed, "https://") {
        format!("https://{rest}")
    } else if let Some(rest) = strip_scheme_prefix(trimmed, "http://") {
        format!("http://{rest}")
    } else if let Some(host_cand) = trimmed.split(['/', '?', '#']).next() {
        if is_known_host(host_cand) {
            format!("https://{trimmed}")
        } else {
            return nothing();
        }
    } else {
        return nothing();
    };

    let Ok(url) = url::Url::parse(&normalized_url) else {
        return error_outcome("Malformed URL");
    };
    let host = url.host_str().unwrap_or("");
    let trusted = is_known_host(host);
    let origin = format!(
        "{}://{}{}",
        url.scheme(),
        host,
        url.port().map(|p| format!(":{p}")).unwrap_or_default()
    );
    let raw_path = url.path().to_string();
    let query_params: Vec<(String, String)> = url.query().map(parse_query).unwrap_or_default();

    // Fragment shortcut: `#cordn1...?m=...` wins over any path!
    if let Some(frag) = url.fragment() {
        let (frag_path, frag_params) = split_path_query(frag);
        if looks_like_checksummed_cordn(frag_path) {
            return parse_group_segment(frag_path, &frag_params, false, GroupTarget::Chat);
        }
    }

    // Handle staircase.chat `/app` deployment prefix
    let mut effective_path = raw_path.as_str();
    let mut is_app_root = false;
    if is_staircase_host(host) && (effective_path == "/app" || effective_path == "/app/") {
        is_app_root = true;
        effective_path = "/";
    } else if is_staircase_host(host) && effective_path.starts_with("/app/") {
        effective_path = &effective_path[4..];
    }

    // Check if URL has an explicit route (i.e. non-root path)
    let has_path_route = effective_path != "/" && !effective_path.is_empty();
    if has_path_route {
        let out = parse_route(effective_path, &query_params, trusted, Some(host), &origin);
        if out.link.is_some() || out.error.is_some() {
            return out;
        }
        return nothing();
    }

    // Fragment route `#/chat/...` when at root (or `/app/`)
    if let Some(frag) = url.fragment()
        && frag.starts_with('/')
    {
        let (frag_path, frag_params) = split_path_query(frag);
        return parse_route(frag_path, &frag_params, trusted, Some(host), &origin);
    }

    // Bare `/app` or `/app/` on staircase.chat returns AppPage::Home with original `/app` or `/app/` path
    if is_app_root {
        return ParseOutcome {
            link: Some(CordnLink::AppPage {
                page: AppPageKind::Home,
                path: raw_path,
                origin,
            }),
            error: None,
            dissection: vec![("Type".into(), "Home page".into())],
        };
    }

    parse_route(effective_path, &query_params, trusted, Some(host), &origin)
}

/// Parses either a standalone link or prose containing an embedded Staircase/Cordn link.
pub fn parse(input: &str) -> ParseOutcome {
    let direct = parse_single(input);
    if direct.link.is_some() || direct.error.is_some() {
        return direct;
    }

    for token in input.split_whitespace() {
        let res = parse_single(token);
        if res.link.is_some() || res.error.is_some() {
            return res;
        }
    }
    nothing()
}

/// Parses a user target (`npub1`, `nprofile1`, `nostr:...`, `64-hex`, or `/p/...` URL)
/// into `(pubkey_hex, relay_hints)`.
pub fn parse_user_target(input: &str) -> Option<(String, Vec<String>)> {
    if let Some(hit) = parse_pubkey_or_nprofile(input) {
        return Some(hit);
    }
    match parse(input).link? {
        CordnLink::Identity { pubkey, relays } => Some((pubkey, relays)),
        CordnLink::Profile {
            pubkey: Some(pubkey),
            relays,
            ..
        } => Some((pubkey, relays)),
        _ => None,
    }
}

/// Parses a coordinator target (`cordn1`, `npub1`, `nprofile1`, `nostr:...`, `64-hex`,
/// `/#cordn1...?m=...`, or `/#/chat/coordinators?c=...` URL) into `(pubkey_hex, relay_hints, optional_label)`.
pub fn parse_coordinator_target(input: &str) -> Option<(String, Vec<String>, Option<String>)> {
    if let Some((pk, rels)) = parse_pubkey_or_nprofile(input) {
        return Some((pk, rels, None));
    }
    match parse(input).link? {
        CordnLink::Coordinator {
            pubkey,
            relays,
            label,
            ..
        } => Some((pubkey, relays, label)),
        CordnLink::Group {
            reference,
            metadata,
            ..
        } => {
            let pk = reference.coordinator_pubkey?;
            Some((pk, reference.relays, metadata.and_then(|m| m.name)))
        }
        CordnLink::Profile {
            coordinator: Some(coord),
            ..
        } => Some((coord.pubkey, coord.relays, None)),
        CordnLink::Identity { pubkey, relays } => Some((pubkey, relays, None)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::md::TIP_OUTER_KIND;

    const COORD: &str = "92753cbe63e943d0c4a0c61d745437892af6e98f179ce04a7a863aad4e00b1a5";
    const PERSON: &str = "3bf0c63fcb93463407af97a5e5ee64fa883d107ef9e558472c4eb9aaaefa459d";
    const NPROFILE_COORD: &str = "nprofile1qyvhwumn8ghj7un9d3shjtnrdah8getcw3mx6tn0wfnszxnhwden5te0wfjkcctexghxxmmww3jhsarkd5hx7un8qyt8wumn8ghj7un9d3shjtnswf5k6ctv9ehx2aqqyzf82097v05585xy5rrp6az5x7yj4ahf3uteecz202rr4t2wqzc62grehpz";
    const NPUB_PERSON: &str = "npub180cvv07tjdrrgpa0j7j7tmnyl2yr6yr7l8j4s3evf6u64th6gkwsyjh6w6";
    const GID: &str = "48ea0377-8a10-4383-9129-a928ceae0232";
    const CORDN1_FULL: &str = "cordn1qgvhwumn8ghj7un9d3shjtnrdah8getcw3mx6tn0wfnszgyjw57tuclfg0gvfgxxr469gduf9tmwnrchnnsy575x82k5uq9355qzgdpcv4snqvehxuknscf3xqkngvecxvknjvfj8ykkzwfj8p3k2ct9xqerxvsxyv7kn";
    const CORDN1_BARE: &str =
        "cordn1qqjrgwr9vycrxdeh95uxzvfs956rxwpn95unzv3e94snjv3cvdjkzefsxgeny0274hr";
    const META: &str = "eyJuYW1lIjoiQ29yZG4iLCJpY29uIjoi8J-qnCJ9";

    #[test]
    fn parses_the_welcome_group_link() {
        let out = parse(instance::active().welcome_group_link);
        assert!(out.error.is_none(), "unexpected error: {:?}", out.error);
        match out.link {
            Some(CordnLink::Group {
                reference,
                metadata,
                target,
            }) => {
                assert_eq!(reference.gid, "b34dd864-e345-46c8-b73e-e434e374506d");
                assert_eq!(
                    metadata.as_ref().and_then(|m| m.name.as_deref()),
                    Some("The Hushroom")
                );
                assert_eq!(target, GroupTarget::Chat);
            }
            other => panic!("unexpected parsed link: {other:?}"),
        }
    }

    /// Links Staircase writes, and those Hushroom wrote before it moved to
    /// cordn.net, are still read.
    #[test]
    fn parses_staircase_chat_links() {
        let group = |link: &str| match parse(link).link {
            Some(CordnLink::Group {
                reference,
                metadata,
                target,
            }) => (reference.gid, metadata.and_then(|m| m.name), target),
            other => panic!("not read as a group: {link}: {other:?}"),
        };
        let want = (GID.to_owned(), Some("Cordn".to_owned()), GroupTarget::Chat);
        for link in [
            format!("https://staircase.chat/app/#{CORDN1_FULL}?m={META}"),
            format!("https://www.staircase.chat/app/#{CORDN1_FULL}?m={META}"),
            format!("staircase.chat/app/#{CORDN1_FULL}?m={META}"),
            format!("{CORDN1_FULL}?m={META}"),
            format!("https://cordn.net/chat/{CORDN1_FULL}?m={META}"),
        ] {
            assert_eq!(group(&link), want, "{link}");
        }
        // the old welcome group's Staircase link is the same group as its
        // cordn.net form — a different room than the new welcome group
        let old_welcome = "https://staircase.chat/app/#cordn1qgwhwumn8ghj7cm0wfjxutnxv4jkguewwfjkccte9e6x7mmvwvqjqs8q8exe2f7vx7yu36czgajdktxveysseldw3xqhx4tp7y7wk9hpqqjrjvtxxcmk2ce395ckvepe956rgdps943rvcnr94nrgdnp8qer2vesvy6k2jv4wzt?m=eyJuYW1lIjoiV2VsY29tZSBDb3JkbiBTdGFpcmNhc2UifQ";
        assert_eq!(
            parse(old_welcome),
            parse(
                "https://cordn.net/chat/cordn1qgwhwumn8ghj7cm0wfjxutnxv4jkguewwfjkccte9e6x7mmvwvqjqs8q8exe2f7vx7yu36czgajdktxveysseldw3xqhx4tp7y7wk9hpqqjrjvtxxcmk2ce395ckvepe956rgdps943rvcnr94nrgdnp8qer2vesvy6k2jv4wzt?m=eyJuYW1lIjoiV2VsY29tZSBDb3JkbiBTdGFpcmNhc2UifQ"
            )
        );

        assert_eq!(
            parse(&format!(
                "https://staircase.chat/app/#/chat/coordinators?c={NPROFILE_COORD}&label=Home"
            ))
            .link,
            Some(CordnLink::Coordinator {
                pubkey: COORD.into(),
                relays: vec![
                    "wss://relay.contextvm.org".into(),
                    "wss://relay2.contextvm.org".into(),
                    "wss://relay.primal.net".into(),
                ],
                label: Some("Home".into()),
                color: None,
                is_default: false,
            })
        );
        assert!(matches!(
            parse("https://staircase.chat/app/").link,
            Some(CordnLink::AppPage {
                page: AppPageKind::Home,
                ..
            })
        ));
    }

    /// `hushroom://` is the app's own scheme: the same routes `cordn://`
    /// names, which hush.hivetalk.org's pages and the OS hand over.
    #[test]
    fn parses_hushroom_scheme_links() {
        let group = |link: &str| match parse(link).link {
            Some(CordnLink::Group {
                reference,
                metadata,
                target,
            }) => (reference.gid, metadata.and_then(|m| m.name), target),
            other => panic!("not read as a group: {link}: {other:?}"),
        };
        let want = (GID.to_owned(), Some("Cordn".to_owned()), GroupTarget::Chat);
        for link in [
            format!("hushroom://chat/{CORDN1_FULL}?m={META}"),
            format!("HUSHROOM://chat/{CORDN1_FULL}?m={META}"),
            format!("cordn://chat/{CORDN1_FULL}?m={META}"),
        ] {
            assert_eq!(group(&link), want, "{link}");
        }
        // a bare code under the scheme carries no share metadata
        for link in [
            format!("hushroom://{CORDN1_FULL}"),
            format!("hushroom:{CORDN1_FULL}"),
        ] {
            assert_eq!(
                group(&link),
                (GID.to_owned(), None, GroupTarget::Chat),
                "{link}"
            );
        }
        // every route reads the same under either app scheme
        for route in [
            format!("chat/coordinators?c={NPROFILE_COORD}&label=Home"),
            format!("p/{NPUB_PERSON}"),
            format!("chat/{CORDN1_FULL}/e/{}", "a".repeat(64)),
        ] {
            assert_eq!(
                parse(&format!("hushroom://{route}")).link,
                parse(&format!("cordn://{route}")).link,
                "{route}"
            );
        }
        // and a hush.hivetalk.org page carries the same routes the app opens
        assert_eq!(
            parse(&format!(
                "https://hush.hivetalk.org/chat/coordinators?c={NPROFILE_COORD}&label=Home"
            ))
            .link,
            parse(&format!(
                "hushroom://chat/coordinators?c={NPROFILE_COORD}&label=Home"
            ))
            .link,
        );
        assert!(matches!(
            parse("https://hush.hivetalk.org/p/alice").link,
            Some(CordnLink::Profile { .. })
        ));
    }

    /// The community room's invite as hush.hivetalk.org/chat/ serves it: a
    /// bare cordn1 with no `?m=` metadata.
    #[test]
    fn parses_community_room_link() {
        let code = "cordn1qgwhwumn8ghj7cm0wfjxutnhd9ex2tngd9mx2arpd34jummjvuqjqnksxlc6lcxalact8vlc64hh9x3gsd0p6kqn36f2yg984acj0l4sqqjxyve5v3jrsd3594jnxdp4956rvcec943rwvm994jngve5v5enwdp4xqmxgtqxcsp";
        let mut gid = None;
        for link in [
            format!("hushroom://chat/{code}"),
            format!("https://hush.hivetalk.org/chat/{code}"),
            format!("https://cordn.net/chat/{code}"),
        ] {
            match parse(&link).link {
                Some(CordnLink::Group { reference, .. }) => {
                    assert!(!reference.gid.is_empty(), "{link}");
                    match &gid {
                        None => gid = Some(reference.gid.clone()),
                        Some(want) => assert_eq!(&reference.gid, want, "{link}"),
                    }
                }
                other => panic!("community link not read as a group: {link}: {other:?}"),
            }
        }
        // a line-wrapped paste puts whitespace inside the code; the checksum
        // then fails and the link must not resolve to a group
        let broken = format!(
            "hushroom://chat/{}\n   {}",
            &code[..code.len() / 2],
            &code[code.len() / 2..]
        );
        assert!(parse(&broken).link.is_none(), "{broken:?}");
    }

    #[test]
    fn coordinator_and_group_share_round_trips() {
        let relays = vec![
            "wss://relay.contextvm.org".into(),
            "wss://relay2.contextvm.org".into(),
            "wss://relay.primal.net".into(),
        ];
        let cu = coordinator_invite(COORD, &relays, Some("Relay Tools & Friends")).unwrap();
        assert_eq!(
            cu,
            format!(
                "https://cordn.net/chat/coordinators?c={NPROFILE_COORD}&label=Relay%20Tools%20%26%20Friends"
            )
        );
        assert_eq!(
            parse(&cu).link,
            Some(CordnLink::Coordinator {
                pubkey: COORD.into(),
                relays: relays.clone(),
                label: Some("Relay Tools & Friends".into()),
                color: None,
                is_default: false,
            })
        );

        let gref = GroupRef::new(
            GID,
            Some(COORD.into()),
            vec!["wss://relay.contextvm.org".into()],
        );
        let gs = group_share(&gref, Some("Cordn"), Some("🪜")).unwrap();
        assert_eq!(gs, format!("https://cordn.net/chat/{CORDN1_FULL}?m={META}"));
        assert_eq!(
            parse(&gs).link,
            Some(CordnLink::Group {
                reference: gref.clone(),
                metadata: Some(ShareMetadata {
                    name: Some("Cordn".into()),
                    icon: Some("🪜".into())
                }),
                target: GroupTarget::Chat,
            })
        );

        let ms = message_share(&gref, &"a".repeat(64)).unwrap();
        assert_eq!(
            ms,
            format!("https://cordn.net/chat/{CORDN1_FULL}/e/{}", "a".repeat(64))
        );
        assert!(matches!(
            parse(&ms).link,
            Some(CordnLink::Group { target: GroupTarget::Message(id), .. }) if id == "a".repeat(64)
        ));

        let coordinator = Nprofile {
            pubkey_hex: COORD.into(),
            relays: vec!["wss://relay.contextvm.org".into()],
        };
        let pl = profile_link(PERSON, Some(&coordinator)).unwrap();
        assert!(pl.starts_with(&format!("https://cordn.net/p/{NPUB_PERSON}?c=nprofile1")));
        assert!(matches!(
            parse(&pl).link,
            Some(CordnLink::Profile { pubkey: Some(pk), coordinator: Some(c), .. })
                if pk == PERSON && c.pubkey == COORD
        ));

        // every link Hushroom makes is on its instance's site, none on Staircase's
        for made in [&cu, &gs, &ms, &pl] {
            assert!(made.starts_with(instance::active().web_origin), "{made}");
            assert!(!made.to_ascii_lowercase().contains("staircase"), "{made}");
        }
    }

    #[test]
    fn route_variants_and_rejections() {
        // Untrusted foreign host cannot carry unchecksummed routes
        assert!(parse("https://other.example/p/alice").link.is_none());
        assert!(parse("https://other.example/#/p/alice").link.is_none());
        assert!(parse("https://other.example/chat/news").link.is_none());
        // Trusted host carries them
        assert!(matches!(
            parse("https://staircase.chat/app/#/p/alice").link,
            Some(CordnLink::Profile { nip05: Some(n), .. }) if n == "alice@cordn.net"
        ));
        // Foreign host CAN carry checksummed cordn1 in fragment
        assert!(matches!(
            parse(&format!("https://other.example/#{CORDN1_BARE}")).link,
            Some(CordnLink::Group { reference, .. }) if reference.gid == GID
        ));
        // Refuses nsec loudly
        let sec = parse("nsec1vl029mgpspedva04g90vltkh6fvh240zqtv9k0t9af8935ke9laqsnlfe5");
        assert!(sec.link.is_none());
        assert!(sec.error.as_deref().unwrap_or("").contains("secret"));
        // Embedded prose
        let prose = parse(&format!(
            "Join me: https://cordn.net/chat/coordinators?c={NPROFILE_COORD} — see you!"
        ));
        assert!(matches!(prose.link, Some(CordnLink::Coordinator { .. })));
        // Bare npub / nprofile
        assert!(matches!(
            parse(NPUB_PERSON).link,
            Some(CordnLink::Identity { pubkey, .. }) if pubkey == PERSON
        ));
        // App path preservation
        assert_eq!(
            parse("https://staircase.chat/app/").link,
            Some(CordnLink::AppPage {
                page: AppPageKind::Home,
                path: "/app/".into(),
                origin: "https://staircase.chat".into(),
            })
        );
        // Connection string
        let cs = crate::md::encode_connection_string(
            &Naddr {
                kind: u32::from(TIP_OUTER_KIND),
                pubkey_hex: PERSON.into(),
                identifier: "d".into(),
                relays: vec!["wss://relay.example".into()],
            },
            &"1".repeat(64),
        )
        .unwrap();
        assert!(matches!(
            parse(&cs).link,
            Some(CordnLink::Connection { .. })
        ));
    }

    #[test]
    fn a_coordinator_link_follows_the_invite_style() {
        let pk = "ab".repeat(32);
        let relays = vec!["wss://relay.example.com".to_owned()];
        let made = coordinator_invite(&pk, &relays, Some("Home base")).unwrap();
        let (_, tail) = made.split_once("chat/coordinators?c=").unwrap();
        let nprofile = tail.split('&').next().unwrap();

        // Staircase's fragment form, as it once was written, is restyled too
        let staircase = format!(
            "https://staircase.chat/app/#/chat/coordinators?c={nprofile}&label=Home%20base"
        );
        assert_eq!(
            restyle_coordinator_link(&staircase, InviteLinkStyle::Raw, None),
            nprofile
        );
        // cordn.net's is the path its own share button writes, with no label
        let cordn = restyle_coordinator_link(&made, InviteLinkStyle::CordnWeb, None);
        assert_eq!(
            cordn,
            format!("https://cordn.net/chat/coordinators?c={nprofile}")
        );
        // hush.hivetalk.org's opens the app when it is installed
        let hush = restyle_coordinator_link(&made, InviteLinkStyle::HiveTalk, None);
        assert_eq!(
            hush,
            format!("https://hush.hivetalk.org/chat/coordinators?c={nprofile}")
        );
        let custom =
            restyle_coordinator_link(&made, InviteLinkStyle::Custom, Some("chat.example.org"));
        assert_eq!(
            custom,
            format!("https://chat.example.org/chat/coordinators?c={nprofile}")
        );
        // and one already in that form can be put in another
        assert_eq!(
            restyle_coordinator_link(&cordn, InviteLinkStyle::Custom, Some("chat.example.org")),
            custom
        );

        // with no web address, the coordinator's reference alone
        for bare in [
            restyle_coordinator_link(&made, InviteLinkStyle::Raw, None),
            restyle_coordinator_link(&made, InviteLinkStyle::Custom, Some("  ")),
        ] {
            assert_eq!(bare, nprofile);
            assert!(bare.starts_with("nprofile1"));
        }

        // every form is read back as the same coordinator
        for link in [
            made.clone(),
            staircase,
            cordn,
            custom,
            restyle_coordinator_link(&made, InviteLinkStyle::Raw, None),
        ] {
            let Some((got_pk, got_relays, _)) = parse_coordinator_target(&link) else {
                panic!("not read as a coordinator: {link}");
            };
            assert_eq!(got_pk, pk, "{link}");
            assert_eq!(got_relays, relays, "{link}");
        }

        // what is not a coordinator link is left as it is
        let other = "https://example.com/invite/abc";
        assert_eq!(
            restyle_coordinator_link(other, InviteLinkStyle::Raw, None),
            other
        );
    }

    #[test]
    fn restyles_group_invite_links_across_hosts() {
        let code = format!("{CORDN1_FULL}?m={META}");
        let staircase = format!("https://staircase.chat/app/#{code}");
        // cordn.net opens a group at a path; it has no `/app` page
        let cordn = format!("https://cordn.net/chat/{code}");

        // web -> web swaps only the host prefix, metadata intact
        assert_eq!(
            restyle_group_link(&staircase, InviteLinkStyle::CordnWeb, None),
            cordn
        );
        // both are read back as the same group, with its name
        let read = |link: &str| match parse(link).link {
            Some(CordnLink::Group {
                reference,
                metadata,
                ..
            }) => (reference.gid, metadata.and_then(|m| m.name)),
            other => panic!("not read as a group: {link}: {other:?}"),
        };
        assert_eq!(read(&cordn), read(&staircase));
        assert!(read(&cordn).1.is_some());
        // the instance's own link is cordn.net's form
        let gref = GroupRef::new(
            GID,
            Some(COORD.into()),
            vec!["wss://relay.contextvm.org".into()],
        );
        assert_eq!(
            group_share(&gref, Some("Cordn"), Some("🪜")).unwrap(),
            cordn
        );
        // web -> raw strips the prefix entirely
        assert_eq!(
            restyle_group_link(&staircase, InviteLinkStyle::Raw, None),
            code
        );
        // raw -> web prefixes the bare code
        assert_eq!(
            restyle_group_link(&code, InviteLinkStyle::CordnWeb, None),
            cordn
        );
        // hush.hivetalk.org is cordn.net's path form on Hushroom's own site
        let hush = format!("https://hush.hivetalk.org/chat/{code}");
        assert_eq!(
            restyle_group_link(&code, InviteLinkStyle::HiveTalk, None),
            hush
        );
        assert_eq!(read(&hush), read(&cordn));
        // unrecognized input passes through unchanged
        let other = "https://example.com/invite/abc";
        assert_eq!(restyle_group_link(other, InviteLinkStyle::Raw, None), other);
        // custom origins normalize scheme and trailing slash
        assert_eq!(
            restyle_group_link(
                &code,
                InviteLinkStyle::Custom,
                Some("relay.example.com/app")
            ),
            format!("https://relay.example.com/app/#{code}")
        );
        // custom without a usable origin degrades to the raw code
        assert_eq!(
            restyle_group_link(&staircase, InviteLinkStyle::Custom, Some("   ")),
            code
        );
        assert_eq!(
            normalize_custom_origin("cordn.net"),
            Some("https://cordn.net/".to_owned())
        );
        // serde names stay snake_case for the persisted preference
        assert_eq!(
            serde_json::to_string(&InviteLinkStyle::CordnWeb).unwrap(),
            "\"cordn_web\""
        );
        assert_eq!(
            serde_json::to_string(&InviteLinkStyle::HiveTalk).unwrap(),
            "\"hive_talk\""
        );
        assert_eq!(
            serde_json::from_str::<InviteLinkStyle>("\"hive_talk\"").unwrap(),
            InviteLinkStyle::HiveTalk
        );
        // the staircase.chat style is no longer offered: a saved one reads as cordn.net
        assert_eq!(
            serde_json::from_str::<InviteLinkStyle>("\"staircase_web\"").unwrap(),
            InviteLinkStyle::CordnWeb
        );
        assert!(
            InviteLinkStyle::ALL
                .iter()
                .all(|style| !style.label().contains("staircase"))
        );
        // a preference the file does not carry — a fresh install — writes
        // hush.hivetalk.org links, which offer the app before the web client
        assert_eq!(InviteLinkStyle::default(), InviteLinkStyle::HiveTalk);
    }

    #[test]
    fn parses_cordn1_and_mycelium_coordinator_inputs() {
        let (pk1, rel1, lbl1) = parse_coordinator_target(CORDN1_FULL).unwrap();
        assert_eq!(pk1, COORD);
        assert!(!rel1.is_empty());
        assert!(lbl1.is_none());

        let myc_group = format!("https://mycelium.social/#{CORDN1_FULL}?m={META}");
        let (pk2, rel2, lbl2) = parse_coordinator_target(&myc_group).unwrap();
        assert_eq!(pk2, COORD);
        assert!(!rel2.is_empty());
        assert_eq!(lbl2.as_deref(), Some("Cordn"));

        let myc_coord = format!(
            "https://mycelium.social/#/chat/coordinators?c={NPROFILE_COORD}&label=Mycelium"
        );
        let (pk3, rel3, lbl3) = parse_coordinator_target(&myc_coord).unwrap();
        assert_eq!(pk3, COORD);
        assert!(!rel3.is_empty());
        assert_eq!(lbl3.as_deref(), Some("Mycelium"));

        assert!(parse_coordinator_target(CORDN1_BARE).is_none());
    }
}
