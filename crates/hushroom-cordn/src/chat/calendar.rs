//! Calendar events in a group (`spec/applications/calendar-events.md`): the
//! NIP-52 tag shapes, carried as ordinary group messages.
//!
//! The group is the calendar. An event is addressed by its kind, its author
//! and its `d` tag, and a later message with the same three replaces the one
//! before. Its author cancels it with a kind-5 message naming that address.
//! An answer (RSVP) is one per member and event, the latest standing, and is
//! never a row of its own in the conversation.

use crate::chat::annotations::ChatMessageLike;
use crate::chat::kinds::{
    KIND_CALENDAR_DATE, KIND_CALENDAR_RSVP, KIND_CALENDAR_TIME, KIND_DELETION,
};
use std::collections::HashMap;

/// The most days one event is spread over when its days are listed. A longer
/// event is still read; the list stops here, so that one message cannot make
/// a list of millions.
pub const MAX_DAYS: usize = 366;

/// The last second of the year 9999. A time past it has no four-digit year
/// and is refused, so that every time taken can be shown.
pub const MAX_TIMESTAMP: i64 = 253_402_300_799;

const DAY: i64 = 86_400;

pub fn is_event_kind(kind: i32) -> bool {
    matches!(kind, KIND_CALENDAR_DATE | KIND_CALENDAR_TIME)
}

/// A member's answer to an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Rsvp {
    Accepted,
    Tentative,
    Declined,
}

impl Rsvp {
    pub const ALL: [Self; 3] = [Self::Accepted, Self::Tentative, Self::Declined];

    pub fn wire(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Tentative => "tentative",
            Self::Declined => "declined",
        }
    }

    pub fn from_wire(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|status| status.wire() == s)
    }

    /// The words on its button, which also go out as the message's text for
    /// a client that reads no answers.
    pub fn label(self) -> &'static str {
        match self {
            Self::Accepted => "Going",
            Self::Tentative => "Maybe",
            Self::Declined => "Can't go",
        }
    }
}

// ---- Dates

/// Days since 1970-01-01 of a date in the proleptic Gregorian calendar.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The date that many days after 1970-01-01, as year, month and day.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// Days since 1970-01-01 of a `YYYY-MM-DD` date, if it is one that exists.
pub fn date_to_days(date: &str) -> Option<i64> {
    let bytes = date.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let number = |range: std::ops::Range<usize>| -> Option<i64> {
        let part = &date[range];
        part.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| part.parse().ok())
            .flatten()
    };
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    if !(1..=12).contains(&month) || day < 1 {
        return None;
    }
    let days = days_from_civil(year, month, day);
    // A day past the month's end lands in the next month.
    (civil_from_days(days) == (year, month, day)).then_some(days)
}

/// The `YYYY-MM-DD` date that many days after 1970-01-01.
pub fn days_to_date(days: i64) -> String {
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

// ---- Text and links

fn has_control_chars(s: &str) -> bool {
    s.chars().any(|c| {
        let code = c as u32;
        code <= 0x1f || (0x7f..=0x9f).contains(&code)
    })
}

fn is_bidi(c: char) -> bool {
    matches!(
        c,
        '\u{061c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}'
    )
}

/// Text shown as it stands: not empty, nothing to trim, and no character
/// that hides or reorders what is read.
fn is_display_text(value: &str) -> bool {
    !value.is_empty()
        && value.trim() == value
        && !has_control_chars(value)
        && !value.chars().any(is_bidi)
}

/// A description: display text in which line breaks are allowed.
fn is_description(value: &str) -> bool {
    is_display_text(&value.replace(['\r', '\n'], " "))
}

/// Whether `value` is a web address a card may link to: one the URL
/// standard reads as `http` or `https` with a host, which is what the web
/// client's `new URL()` takes, so that the two agree on which events they
/// show. A space in a path is such an address. Control and direction
/// characters are refused on top of that, since the address is shown.
pub fn is_http_url(value: &str) -> bool {
    if value.chars().any(|c| c.is_control() || is_bidi(c)) {
        return false;
    }
    url::Url::parse(value)
        .is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.has_host())
}

/// Whether `value` has the shape of an IANA zone name such as
/// `Europe/Lisbon`. Nothing here holds the list of zones, so a name of the
/// right shape that no zone has is let through; it is only ever shown.
fn is_zone_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-' | b'+'))
}

fn is_identifier(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn normal_pubkey(value: &str) -> Option<String> {
    (value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| value.to_ascii_lowercase())
}

// ---- An event, as its message states it

/// What one message says an event is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventDefinition {
    pub d: String,
    pub kind: i32,
    pub all_day: bool,
    pub title: String,
    pub description: String,
    pub summary: String,
    pub location: String,
    /// A cover picture's address, or empty.
    pub image: String,
    pub links: Vec<String>,
    /// Unix seconds. For an all-day event, midnight UTC of its first day.
    pub start: i64,
    /// Unix seconds, and not part of the event. For an all-day event,
    /// midnight UTC of the day after its last; for a timed event with no
    /// end, the same as `start`.
    pub end: i64,
    /// For an all-day event, its first day as written; otherwise empty.
    pub start_date: String,
    /// For an all-day event that states an end, that end as written: the
    /// day after its last. Otherwise empty.
    pub end_date: String,
    pub start_tzid: String,
    pub end_tzid: String,
}

impl EventDefinition {
    /// The last day of an all-day event, as a `YYYY-MM-DD` date.
    pub fn last_date(&self) -> String {
        days_to_date(self.end / DAY - 1)
    }

    /// The days an all-day event covers, as its author wrote them, first to
    /// last. Dates of such an event belong to no zone.
    pub fn all_day_dates(&self) -> Vec<String> {
        let first = self.start / DAY;
        let after = self.end / DAY;
        (first..after).take(MAX_DAYS).map(days_to_date).collect()
    }
}

const SCALAR_TAGS: [&str; 9] = [
    "d",
    "title",
    "start",
    "end",
    "start_tzid",
    "end_tzid",
    "location",
    "image",
    "summary",
];

/// Reads an event from a message, or nothing when the message is not one or
/// breaks a rule of the format. Such a message is shown as an event that
/// cannot be read and never as an event.
pub fn parse_event(kind: i32, content: &str, tags: &[Vec<String>]) -> Option<EventDefinition> {
    if !is_event_kind(kind) {
        return None;
    }
    let mut scalars: HashMap<&str, &str> = HashMap::new();
    let mut links: Vec<String> = Vec::new();
    for tag in tags {
        let Some(name) = tag.first().map(String::as_str) else {
            continue;
        };
        if name == "r" {
            if tag.len() != 2 || !is_http_url(&tag[1]) {
                return None;
            }
            if !links.contains(&tag[1]) {
                links.push(tag[1].clone());
            }
            continue;
        }
        if !SCALAR_TAGS.contains(&name) {
            continue;
        }
        if tag.len() != 2 || scalars.insert(name, &tag[1]).is_some() {
            return None;
        }
    }
    let scalar = |name: &str| scalars.get(name).copied().unwrap_or("");

    let d = scalar("d");
    if !is_identifier(d) {
        return None;
    }
    let title = scalar("title");
    if !is_display_text(title) {
        return None;
    }
    let description = content.trim();
    if !description.is_empty() && !is_description(description) {
        return None;
    }
    let summary = scalar("summary");
    let location = scalar("location");
    if [summary, location]
        .iter()
        .any(|text| !text.is_empty() && !is_display_text(text))
    {
        return None;
    }
    let image = scalar("image");
    if !image.is_empty() && !is_http_url(image) {
        return None;
    }
    let start_tzid = scalar("start_tzid");
    let end_tzid = scalars.get("end_tzid").copied().unwrap_or(start_tzid);
    if [start_tzid, end_tzid]
        .iter()
        .any(|zone| !zone.is_empty() && !is_zone_name(zone))
    {
        return None;
    }
    let (start_tag, end_tag) = (scalar("start"), scalar("end"));

    let (all_day, start, end) = if kind == KIND_CALENDAR_DATE {
        let start = date_to_days(start_tag)? * DAY;
        let end = match end_tag {
            "" => start + DAY,
            end => date_to_days(end)? * DAY,
        };
        if end <= start {
            return None;
        }
        (true, start, end)
    } else {
        let seconds = |text: &str| -> Option<i64> {
            (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
                .then(|| text.parse::<i64>().ok())
                .flatten()
                .filter(|at| (1..=MAX_TIMESTAMP).contains(at))
        };
        let start = seconds(start_tag)?;
        let end = match end_tag {
            "" => start,
            end => seconds(end).filter(|end| *end > start)?,
        };
        (false, start, end)
    };

    Some(EventDefinition {
        d: d.to_owned(),
        kind,
        all_day,
        title: title.to_owned(),
        description: description.to_owned(),
        summary: summary.to_owned(),
        location: location.to_owned(),
        image: image.to_owned(),
        links,
        start,
        end,
        start_date: if all_day {
            start_tag.to_owned()
        } else {
            String::new()
        },
        end_date: if all_day {
            end_tag.to_owned()
        } else {
            String::new()
        },
        start_tzid: start_tzid.to_owned(),
        end_tzid: end_tzid.to_owned(),
    })
}

// ---- Writing an event

/// When an event being written happens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DraftTiming {
    /// Whole days: the first as `YYYY-MM-DD`, and the last when it is
    /// another day.
    AllDay { first: String, last: Option<String> },
    /// From one moment to another, in Unix seconds, with the IANA name of
    /// the zone they were chosen in, or an empty name when it is unknown.
    Timed {
        start: i64,
        end: Option<i64>,
        zone: String,
    },
}

/// An event as its form has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventDraft {
    pub title: String,
    pub description: String,
    pub location: String,
    pub link: String,
    pub image: String,
    pub timing: DraftTiming,
}

/// A new event's `d` tag: 32 lowercase hex digits, as the reference client
/// writes it.
pub fn new_identifier() -> String {
    let mut bytes = [0u8; 16];
    rand::RngCore::fill_bytes(&mut rand::rng(), &mut bytes);
    hex::encode(bytes)
}

/// The message that states `draft` as the event `d` of its sender: its kind,
/// its text and its tags. Every revision of an event is written with the
/// `d` of the first. What another client would refuse is refused here, with
/// the reason in words for the form.
pub fn event_message(
    d: &str,
    draft: &EventDraft,
) -> Result<(i32, String, Vec<Vec<String>>), String> {
    if !is_identifier(d) {
        return Err("This event has no usable identifier".into());
    }
    let title = draft.title.trim();
    let description = draft.description.trim();
    let location = draft.location.trim();
    let link = draft.link.trim();
    let image = draft.image.trim();
    if title.is_empty() {
        return Err("Give the event a title".into());
    }
    if !is_display_text(title) {
        return Err("The title has characters that cannot be shown".into());
    }
    if !description.is_empty() && !is_description(description) {
        return Err("The description has characters that cannot be shown".into());
    }
    if !location.is_empty() && !is_display_text(location) {
        return Err("The location has characters that cannot be shown".into());
    }
    if !link.is_empty() && !is_http_url(link) {
        return Err("The link has to be a web address that starts with https://".into());
    }
    if !image.is_empty() && !is_http_url(image) {
        return Err("The picture has to be a web address that starts with https://".into());
    }

    let tag = |name: &str, value: &str| vec![name.to_owned(), value.to_owned()];
    let mut tags = vec![tag("d", d), tag("title", title)];
    let kind = match &draft.timing {
        DraftTiming::AllDay { first, last } => {
            let first_day = date_to_days(first).ok_or("Pick a start date, as 2026-12-24")?;
            tags.push(tag("start", first));
            if let Some(last) = last.as_deref().filter(|last| last != first) {
                let last_day = date_to_days(last).ok_or("Pick an end date, as 2026-12-24")?;
                if last_day < first_day {
                    return Err("The last day is before the first".into());
                }
                // The format's end is the day after the last.
                tags.push(tag("end", &days_to_date(last_day + 1)));
            }
            KIND_CALENDAR_DATE
        }
        DraftTiming::Timed { start, end, zone } => {
            let in_range = |at: &i64| (1..=MAX_TIMESTAMP).contains(at);
            if !in_range(start) || end.as_ref().is_some_and(|end| !in_range(end)) {
                return Err("Pick a date and time".into());
            }
            if end.is_some_and(|end| end <= *start) {
                return Err("The end has to be after the start".into());
            }
            tags.push(tag("start", &start.to_string()));
            if let Some(end) = end {
                tags.push(tag("end", &end.to_string()));
            }
            // The UTC days it touches, for clients that look events up by
            // day. Nothing here reads them back.
            let last = end.map_or(*start, |end| end - 1);
            for day in (start.div_euclid(DAY)..=last.div_euclid(DAY)).take(MAX_DAYS) {
                tags.push(tag("D", &day.to_string()));
            }
            if is_zone_name(zone) {
                tags.push(tag("start_tzid", zone));
                if end.is_some() {
                    tags.push(tag("end_tzid", zone));
                }
            }
            KIND_CALENDAR_TIME
        }
    };
    if !location.is_empty() {
        tags.push(tag("location", location));
    }
    if !image.is_empty() {
        tags.push(tag("image", image));
    }
    if !link.is_empty() {
        tags.push(tag("r", link));
    }
    tags.push(tag("alt", &format!("Calendar event: {title}")));
    // What is sent is what a reader takes: a draft that passed the checks
    // above and still does not read back is a fault here, not the person's.
    if parse_event(kind, description, &tags).is_none() {
        return Err("This event could not be written in a form other apps read".into());
    }
    Ok((kind, description.to_owned(), tags))
}

// ---- Addresses, answers and cancellations

/// An event's address: its kind, its author and its `d` tag.
pub fn coordinate(kind: i32, author: &str, d: &str) -> String {
    format!("{kind}:{}:{d}", author.to_ascii_lowercase())
}

/// The kind, author and `d` an address names, if it is an event's.
pub fn parse_coordinate(value: &str) -> Option<(i32, String, String)> {
    let mut parts = value.split(':');
    let (kind, author, d) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let kind: i32 = kind.parse().ok().filter(|kind| is_event_kind(*kind))?;
    let author = normal_pubkey(author)?;
    is_identifier(d).then(|| (kind, author, d.to_owned()))
}

/// An event as an answer or a cancellation points at it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventTarget {
    /// The id of its latest revision.
    pub id: String,
    pub kind: i32,
    pub author: String,
    pub d: String,
}

impl EventTarget {
    pub fn coordinate(&self) -> String {
        coordinate(self.kind, &self.author, &self.d)
    }
}

/// The tags of an answer to an event. Its own `d` comes from the event's,
/// so that every device of an account writes the same answer.
pub fn rsvp_tags(event: &EventTarget, status: Rsvp) -> Vec<Vec<String>> {
    let author = event.author.to_ascii_lowercase();
    vec![
        vec!["a".into(), event.coordinate()],
        vec!["e".into(), event.id.clone(), String::new(), author.clone()],
        vec!["d".into(), format!("rsvp-{}", event.d)],
        vec!["status".into(), status.wire().into()],
        vec!["p".into(), author],
        vec!["alt".into(), format!("RSVP: {}", status.label())],
    ]
}

/// The tags of a kind-5 message that cancels an event: its address, which
/// is what cancels it, and its latest revision, so that a client reading
/// no calendar hides that row as a deleted message.
pub fn cancel_tags(event: &EventTarget) -> Vec<Vec<String>> {
    vec![
        vec!["a".into(), event.coordinate()],
        vec![
            "e".into(),
            event.id.clone(),
            String::new(),
            event.author.to_ascii_lowercase(),
        ],
        vec!["k".into(), event.kind.to_string()],
        vec!["alt".into(), "Calendar event cancelled".into()],
    ]
}

fn find_tag<'a>(tags: &'a [Vec<String>], name: &str) -> Option<&'a str> {
    tags.iter()
        .find(|tag| tag.first().is_some_and(|n| n == name))
        .and_then(|tag| tag.get(1))
        .map(String::as_str)
}

/// The event an answer is to, by its address, and the answer.
pub fn parse_rsvp(kind: i32, tags: &[Vec<String>]) -> Option<(String, Rsvp)> {
    if kind != KIND_CALENDAR_RSVP {
        return None;
    }
    let (event_kind, author, d) = parse_coordinate(find_tag(tags, "a")?)?;
    let status = Rsvp::from_wire(find_tag(tags, "status")?)?;
    Some((coordinate(event_kind, &author, &d), status))
}

/// The address of the event a kind-5 message cancels, if it cancels one.
/// Any other kind-5 message deletes a message and is not read here.
pub fn parse_cancellation(kind: i32, tags: &[Vec<String>]) -> Option<String> {
    if kind != KIND_DELETION {
        return None;
    }
    let (event_kind, author, d) = parse_coordinate(find_tag(tags, "a")?)?;
    Some(coordinate(event_kind, &author, &d))
}

// ---- The calendar a group's messages make

/// A member who answered, and where in the stream their answer stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attendee {
    pub pubkey: String,
    pub cursor: i64,
}

/// One event as it stands now: its latest revision, whether it is
/// cancelled, and who answered what.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventCard {
    pub coordinate: String,
    pub author: String,
    /// The id of the latest revision, the one row the conversation shows.
    pub id: String,
    /// Every revision's id, so that a reply to an earlier one finds this.
    pub revision_ids: Vec<String>,
    /// Where the latest revision stands in the stream.
    pub cursor: i64,
    /// When the latest revision says it was written, in seconds.
    pub created_at: i64,
    /// It has been changed since it was first posted.
    pub revised: bool,
    pub cancelled: bool,
    pub definition: EventDefinition,
    pub going: Vec<Attendee>,
    pub maybe: Vec<Attendee>,
    pub declined: Vec<Attendee>,
    pub my_status: Option<Rsvp>,
}

impl EventCard {
    pub fn target(&self) -> EventTarget {
        EventTarget {
            id: self.id.clone(),
            kind: self.definition.kind,
            author: self.author.clone(),
            d: self.definition.d.clone(),
        }
    }

    pub fn answered(&self, status: Rsvp) -> &[Attendee] {
        match status {
            Rsvp::Accepted => &self.going,
            Rsvp::Tentative => &self.maybe,
            Rsvp::Declined => &self.declined,
        }
    }
}

/// Whether `next` replaces `current`: the later by its own clock, and by
/// its place in the stream when the clocks agree.
fn is_newer<M: ChatMessageLike>(next: &M, current: &M) -> bool {
    (next.created_at(), next.cursor()) > (current.created_at(), current.cursor())
}

/// The events a group's messages make, soonest first: the latest revision
/// of each, cancelled only by its author and only after that revision, with
/// one answer for each member who gave any.
pub fn project<M: ChatMessageLike>(messages: &[M], my_pubkey: &str) -> Vec<EventCard> {
    let me = my_pubkey.to_ascii_lowercase();
    struct Revisions<'a, M> {
        latest: &'a M,
        definition: EventDefinition,
        ids: Vec<String>,
    }
    let mut events: HashMap<String, Revisions<'_, M>> = HashMap::new();
    let mut cancellations: HashMap<String, &M> = HashMap::new();
    let mut answers: HashMap<String, HashMap<String, (&M, Rsvp)>> = HashMap::new();

    for message in messages {
        let kind = message.kind();
        if kind == KIND_DELETION {
            // Only the author's count: an address names its author, and
            // anyone else's cancellation must not stand in for theirs.
            let by_author = |address: &str| {
                parse_coordinate(address)
                    .is_some_and(|(_, author, _)| message.sender().eq_ignore_ascii_case(&author))
            };
            if let Some(address) = parse_cancellation(kind, message.tags())
                && by_author(&address)
            {
                let later = cancellations
                    .get(&address)
                    .is_none_or(|current| message.cursor() > current.cursor());
                if later {
                    cancellations.insert(address, message);
                }
            }
        } else if kind == KIND_CALENDAR_RSVP {
            let Some((address, status)) = parse_rsvp(kind, message.tags()) else {
                continue;
            };
            let Some(sender) = normal_pubkey(message.sender()) else {
                continue;
            };
            let by_member = answers.entry(address).or_default();
            let later = by_member
                .get(&sender)
                .is_none_or(|(current, _)| is_newer(message, *current));
            if later {
                by_member.insert(sender, (message, status));
            }
        } else if let Some(definition) = parse_event(kind, message.content(), message.tags()) {
            let Some(author) = normal_pubkey(message.sender()) else {
                continue;
            };
            let address = coordinate(definition.kind, &author, &definition.d);
            match events.get_mut(&address) {
                None => {
                    events.insert(
                        address,
                        Revisions {
                            latest: message,
                            definition,
                            ids: vec![message.id().to_owned()],
                        },
                    );
                }
                Some(known) => {
                    if !known.ids.iter().any(|id| id == message.id()) {
                        known.ids.push(message.id().to_owned());
                    }
                    if is_newer(message, known.latest) {
                        known.latest = message;
                        known.definition = definition;
                    }
                }
            }
        }
    }

    let mut cards: Vec<EventCard> = events
        .into_iter()
        .map(|(address, event)| {
            let author = event.latest.sender().to_ascii_lowercase();
            let cancelled = cancellations
                .get(&address)
                .is_some_and(|cancel| cancel.cursor() > event.latest.cursor());
            let (mut going, mut maybe, mut declined) = (Vec::new(), Vec::new(), Vec::new());
            let mut my_status = None;
            for (pubkey, (message, status)) in answers.remove(&address).unwrap_or_default() {
                if pubkey == me {
                    my_status = Some(status);
                }
                let attendee = Attendee {
                    pubkey,
                    cursor: message.cursor(),
                };
                match status {
                    Rsvp::Accepted => going.push(attendee),
                    Rsvp::Tentative => maybe.push(attendee),
                    Rsvp::Declined => declined.push(attendee),
                }
            }
            for list in [&mut going, &mut maybe, &mut declined] {
                list.sort_by(|a, b| (a.cursor, &a.pubkey).cmp(&(b.cursor, &b.pubkey)));
            }
            EventCard {
                coordinate: address,
                author,
                id: event.latest.id().to_owned(),
                revised: event.ids.len() > 1,
                revision_ids: event.ids,
                cursor: event.latest.cursor(),
                created_at: event.latest.created_at(),
                cancelled,
                definition: event.definition,
                going,
                maybe,
                declined,
                my_status,
            }
        })
        .collect();
    cards.sort_by(|a, b| {
        (a.definition.start, &a.definition.title, &a.coordinate).cmp(&(
            b.definition.start,
            &b.definition.title,
            &b.coordinate,
        ))
    });
    cards
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone)]
    struct Message {
        id: String,
        sender: String,
        kind: i32,
        content: String,
        tags: Vec<Vec<String>>,
        created_at: i64,
        cursor: i64,
    }

    impl ChatMessageLike for Message {
        fn id(&self) -> &str {
            &self.id
        }
        fn sender(&self) -> &str {
            &self.sender
        }
        fn kind(&self) -> i32 {
            self.kind
        }
        fn content(&self) -> &str {
            &self.content
        }
        fn tags(&self) -> &[Vec<String>] {
            &self.tags
        }
        fn created_at(&self) -> i64 {
            self.created_at
        }
        fn at_ms(&self) -> i64 {
            self.created_at * 1000
        }
        fn cursor(&self) -> i64 {
            self.cursor
        }
    }

    fn pk(letter: char) -> String {
        letter.to_string().repeat(64)
    }

    fn tags(pairs: &[(&str, &str)]) -> Vec<Vec<String>> {
        pairs
            .iter()
            .map(|(name, value)| vec![(*name).to_owned(), (*value).to_owned()])
            .collect()
    }

    fn timed(title: &str, start: i64, end: Option<i64>) -> EventDraft {
        EventDraft {
            title: title.into(),
            description: String::new(),
            location: String::new(),
            link: String::new(),
            image: String::new(),
            timing: DraftTiming::Timed {
                start,
                end,
                zone: "Europe/Lisbon".into(),
            },
        }
    }

    /// A message stating `draft` as event `d` of `sender`.
    fn event(id: &str, sender: &str, d: &str, draft: &EventDraft, at: i64, cursor: i64) -> Message {
        let (kind, content, tags) = event_message(d, draft).unwrap();
        Message {
            id: id.into(),
            sender: sender.into(),
            kind,
            content,
            tags,
            created_at: at,
            cursor,
        }
    }

    fn answer(sender: &str, card: &EventTarget, status: Rsvp, at: i64, cursor: i64) -> Message {
        Message {
            id: format!("rsvp-{cursor}"),
            sender: sender.into(),
            kind: KIND_CALENDAR_RSVP,
            content: status.label().into(),
            tags: rsvp_tags(card, status),
            created_at: at,
            cursor,
        }
    }

    fn cancel(sender: &str, card: &EventTarget, cursor: i64) -> Message {
        Message {
            id: format!("cancel-{cursor}"),
            sender: sender.into(),
            kind: KIND_DELETION,
            content: String::new(),
            tags: cancel_tags(card),
            created_at: cursor,
            cursor,
        }
    }

    #[test]
    fn dates_are_read_only_when_they_exist() {
        assert_eq!(date_to_days("1970-01-01"), Some(0));
        assert_eq!(date_to_days("2026-12-24"), Some(20_811));
        assert_eq!(days_to_date(20_811), "2026-12-24");
        assert_eq!(date_to_days("2024-02-29"), Some(19_782));
        for bad in [
            "2026-02-29",
            "2026-13-01",
            "2026-00-10",
            "2026-04-31",
            "2026-1-01",
            "26-12-24",
            "2026/12/24",
            "2026-12-24T00",
            "+026-12-24",
            "",
        ] {
            assert_eq!(date_to_days(bad), None, "{bad}");
        }
        for days in [-1, 0, 59, 60, 365, 19_782, 20_811, 2_932_896] {
            assert_eq!(date_to_days(&days_to_date(days)), Some(days));
        }
    }

    #[test]
    fn a_timed_event_is_written_as_the_reference_client_writes_it() {
        let mut draft = timed("Community meetup", 1_798_142_400, Some(1_798_149_600));
        draft.description = "Bring snacks.\nDoors at six.".into();
        draft.location = "Room 3".into();
        draft.link = "https://example.com/meetup".into();
        let (kind, content, written) =
            event_message("0123456789abcdef0123456789abcdef", &draft).unwrap();
        assert_eq!(kind, KIND_CALENDAR_TIME);
        assert_eq!(content, "Bring snacks.\nDoors at six.");
        assert_eq!(
            written,
            tags(&[
                ("d", "0123456789abcdef0123456789abcdef"),
                ("title", "Community meetup"),
                ("start", "1798142400"),
                ("end", "1798149600"),
                ("D", "20811"),
                ("start_tzid", "Europe/Lisbon"),
                ("end_tzid", "Europe/Lisbon"),
                ("location", "Room 3"),
                ("r", "https://example.com/meetup"),
                ("alt", "Calendar event: Community meetup"),
            ])
        );
        let read = parse_event(kind, &content, &written).unwrap();
        assert!(!read.all_day);
        assert_eq!((read.start, read.end), (1_798_142_400, 1_798_149_600));
        assert_eq!(read.links, ["https://example.com/meetup"]);
        assert_eq!(read.end_tzid, "Europe/Lisbon");

        // With no end it is a moment, and names no end zone.
        let (_, _, written) = event_message("a", &timed("Call", 1_798_142_400, None)).unwrap();
        assert!(
            !written
                .iter()
                .any(|tag| tag[0] == "end" || tag[0] == "end_tzid")
        );
        let read = parse_event(KIND_CALENDAR_TIME, "", &written).unwrap();
        assert_eq!(read.end, read.start);
    }

    #[test]
    fn an_all_day_event_states_the_day_after_its_last_and_reads_back() {
        let mut draft = timed("Retreat", 1, None);
        draft.timing = DraftTiming::AllDay {
            first: "2026-12-30".into(),
            last: Some("2027-01-02".into()),
        };
        let (kind, _, written) = event_message("retreat_1", &draft).unwrap();
        assert_eq!(kind, KIND_CALENDAR_DATE);
        assert!(written.contains(&vec!["start".to_owned(), "2026-12-30".to_owned()]));
        assert!(written.contains(&vec!["end".to_owned(), "2027-01-03".to_owned()]));
        let read = parse_event(kind, "", &written).unwrap();
        assert!(read.all_day);
        assert_eq!(read.last_date(), "2027-01-02");
        assert_eq!(
            read.all_day_dates(),
            ["2026-12-30", "2026-12-31", "2027-01-01", "2027-01-02"]
        );

        // One day states no end, whether the last day is left out or the same.
        for last in [None, Some("2026-12-30".to_owned())] {
            draft.timing = DraftTiming::AllDay {
                first: "2026-12-30".into(),
                last,
            };
            let (_, _, written) = event_message("retreat_1", &draft).unwrap();
            assert!(!written.iter().any(|tag| tag[0] == "end"));
            let read = parse_event(KIND_CALENDAR_DATE, "", &written).unwrap();
            assert_eq!(read.all_day_dates(), ["2026-12-30"]);
        }
    }

    #[test]
    fn a_draft_another_client_would_refuse_is_refused_with_a_reason() {
        let good = timed("Meetup", 1_798_142_400, Some(1_798_149_600));
        assert!(event_message("ok", &good).is_ok());
        let refused = |change: &dyn Fn(&mut EventDraft)| {
            let mut draft = good.clone();
            change(&mut draft);
            event_message("ok", &draft).unwrap_err()
        };
        assert!(refused(&|d| d.title = "  ".into()).contains("title"));
        assert!(refused(&|d| d.title = "a\u{202e}b".into()).contains("title"));
        assert!(refused(&|d| d.location = "a\tb".into()).contains("location"));
        assert!(refused(&|d| d.description = "a\u{7}b".into()).contains("description"));
        assert!(refused(&|d| d.link = "javascript:alert(1)".into()).contains("link"));
        assert!(refused(&|d| d.link = "https://".into()).contains("link"));
        assert!(refused(&|d| d.image = "data:image/png;base64,AA".into()).contains("picture"));
        assert!(
            refused(&|d| d.timing = DraftTiming::Timed {
                start: 100,
                end: Some(100),
                zone: String::new()
            })
            .contains("after the start")
        );
        assert!(
            refused(&|d| d.timing = DraftTiming::Timed {
                start: MAX_TIMESTAMP + 1,
                end: None,
                zone: String::new()
            })
            .contains("date and time")
        );
        assert!(
            refused(&|d| d.timing = DraftTiming::AllDay {
                first: "2026-02-30".into(),
                last: None
            })
            .contains("start date")
        );
        assert!(
            refused(&|d| d.timing = DraftTiming::AllDay {
                first: "2026-03-02".into(),
                last: Some("2026-03-01".into())
            })
            .contains("before the first")
        );
        assert!(event_message("not ok", &good).is_err());
        assert!(event_message(&"x".repeat(65), &good).is_err());
        // Surrounding space is trimmed, not refused.
        let mut spaced = good.clone();
        spaced.title = "  Meetup ".into();
        let (_, _, written) = event_message("ok", &spaced).unwrap();
        assert!(written.contains(&vec!["title".to_owned(), "Meetup".to_owned()]));
    }

    #[test]
    fn a_message_that_breaks_the_format_is_no_event() {
        let base = tags(&[("d", "abc"), ("title", "Meetup"), ("start", "1798142400")]);
        assert!(parse_event(KIND_CALENDAR_TIME, "", &base).is_some());
        let with = |extra: &[(&str, &str)]| {
            let mut all = base.clone();
            all.extend(tags(extra));
            parse_event(KIND_CALENDAR_TIME, "", &all)
        };
        // Unknown tags are passed over; a scalar given twice is not.
        assert!(with(&[("x-color", "red"), ("p", "someone")]).is_some());
        assert!(with(&[("title", "Other")]).is_none());
        assert!(with(&[("location", "a"), ("location", "b")]).is_none());
        // Links: bad ones refuse the event, repeated ones are kept once.
        assert!(with(&[("r", "ftp://example.com")]).is_none());
        let twice = with(&[("r", "https://a.example"), ("r", "https://a.example")]).unwrap();
        assert_eq!(twice.links.len(), 1);
        // A scalar or a link with a third element.
        let mut long = base.clone();
        long.push(vec!["location".into(), "Room".into(), "extra".into()]);
        assert!(parse_event(KIND_CALENDAR_TIME, "", &long).is_none());
        // Times.
        assert!(
            with(&[("end", "1798142400")]).is_none(),
            "an end at the start"
        );
        assert!(with(&[("end", "1798142399")]).is_none());
        assert!(with(&[("end", "1798142401")]).is_some());
        for start in ["0", "-5", "1.5", "1e9", "", "253402300800", " 5"] {
            let tags = tags(&[("d", "abc"), ("title", "Meetup"), ("start", start)]);
            assert!(
                parse_event(KIND_CALENDAR_TIME, "", &tags).is_none(),
                "{start}"
            );
        }
        // A date where a time belongs, and the other way round.
        let dated = tags(&[("d", "abc"), ("title", "Meetup"), ("start", "2026-12-24")]);
        assert!(parse_event(KIND_CALENDAR_TIME, "", &dated).is_none());
        assert!(parse_event(KIND_CALENDAR_DATE, "", &dated).is_some());
        assert!(parse_event(KIND_CALENDAR_DATE, "", &base).is_none());
        let mut ends_first = dated.clone();
        ends_first.extend(tags(&[("end", "2026-12-24")]));
        assert!(parse_event(KIND_CALENDAR_DATE, "", &ends_first).is_none());
        // Identity and text.
        for (d, title) in [
            ("", "Meetup"),
            ("a b", "Meetup"),
            ("abc", ""),
            ("abc", " Meetup"),
        ] {
            let tags = tags(&[("d", d), ("title", title), ("start", "1798142400")]);
            assert!(
                parse_event(KIND_CALENDAR_TIME, "", &tags).is_none(),
                "{d:?} {title:?}"
            );
        }
        assert!(parse_event(KIND_CALENDAR_TIME, "line\nbreaks\r\nare fine", &base).is_some());
        assert!(parse_event(KIND_CALENDAR_TIME, "a\u{0}b", &base).is_none());
        assert!(with(&[("start_tzid", "Europe/Lisbon")]).is_some());
        assert!(with(&[("start_tzid", "Europe/Lis bon")]).is_none());
        assert!(with(&[("image", "https://example.com/a.png")]).is_some());
        assert!(with(&[("image", "file:///etc/passwd")]).is_none());
        // And no other kind is an event.
        assert!(parse_event(9, "", &base).is_none());
    }

    #[test]
    fn a_long_event_is_read_and_its_days_stop_at_the_limit() {
        let tags = tags(&[
            ("d", "abc"),
            ("title", "Sabbatical"),
            ("start", "2026-01-01"),
            ("end", "2036-01-01"),
        ]);
        let read = parse_event(KIND_CALENDAR_DATE, "", &tags).unwrap();
        assert_eq!(read.all_day_dates().len(), MAX_DAYS);
        // Written, a ten-year timed event names no more days than that.
        let draft = timed("Long", 1_798_142_400, Some(1_798_142_400 + 3650 * DAY));
        let (_, _, written) = event_message("abc", &draft).unwrap();
        assert_eq!(written.iter().filter(|tag| tag[0] == "D").count(), MAX_DAYS);
    }

    #[test]
    fn the_latest_revision_stands_and_earlier_ones_still_lead_to_it() {
        let alice = pk('a');
        let first = event("e1", &alice, "meet", &timed("Meetup", 5_000, None), 100, 1);
        let second = event(
            "e2",
            &alice,
            "meet",
            &timed("Meetup, moved", 9_000, None),
            200,
            2,
        );
        // Written earlier by its own clock, though it arrived last.
        let stale = event(
            "e3",
            &alice,
            "meet",
            &timed("Old draft", 1_000, None),
            50,
            3,
        );
        // The same clock: the later place in the stream decides.
        let tie = event(
            "e4",
            &alice,
            "meet",
            &timed("Meetup, final", 9_500, None),
            200,
            4,
        );
        // Another author's event with the same `d` is another event, and so
        // is the same author's all-day event.
        let bobs = event("e5", &pk('b'), "meet", &timed("Bob's", 7_000, None), 100, 5);
        let mut all_day = timed("Day out", 1, None);
        all_day.timing = DraftTiming::AllDay {
            first: "1970-01-01".into(),
            last: None,
        };
        let dated = event("e6", &alice, "meet", &all_day, 100, 6);

        let cards = project(&[first.clone(), second.clone()], &alice);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].id, "e2");
        assert_eq!(cards[0].definition.title, "Meetup, moved");
        assert!(cards[0].revised);
        assert_eq!(cards[0].revision_ids, ["e1", "e2"]);

        let cards = project(&[first, second, stale, tie, bobs, dated], &alice);
        assert_eq!(cards.len(), 3);
        // Soonest first.
        assert_eq!(
            cards
                .iter()
                .map(|c| c.definition.title.as_str())
                .collect::<Vec<_>>(),
            ["Day out", "Bob's", "Meetup, final"]
        );
        let meetup = &cards[2];
        assert_eq!(meetup.id, "e4");
        assert_eq!(meetup.revision_ids.len(), 4);
        assert!(!cards[0].revised && !cards[1].revised);
    }

    #[test]
    fn a_link_is_what_the_web_client_reads_as_one() {
        for good in [
            "https://example.com",
            "HTTP://Example.com/a?b#c",
            "https://example.com/my doc",
            "https:example.com",
            "https://example.com:8443/x",
        ] {
            assert!(is_http_url(good), "{good}");
        }
        for bad in [
            "",
            "example.com",
            "ftp://example.com",
            "https://",
            "https://example.com:abc",
            "https://exa^mple.com",
            "mailto:someone@example.com",
            "https://example.com/\u{202e}gpj.exe",
            "https://example.com/a\tb",
        ] {
            assert!(!is_http_url(bad), "{bad:?}");
        }
    }

    #[test]
    fn only_the_author_cancels_and_a_later_revision_brings_the_event_back() {
        let (alice, bob) = (pk('a'), pk('b'));
        let posted = event("e1", &alice, "meet", &timed("Meetup", 5_000, None), 100, 1);
        let target = project(std::slice::from_ref(&posted), &alice)[0].target();
        assert_eq!(target.coordinate(), format!("31923:{alice}:meet"));

        // Another member's cancellation does nothing.
        let cards = project(&[posted.clone(), cancel(&bob, &target, 2)], &alice);
        assert!(!cards[0].cancelled);
        // Nor does it undo the author's when it comes after it.
        let cards = project(
            &[
                posted.clone(),
                cancel(&alice, &target, 3),
                cancel(&bob, &target, 4),
            ],
            &alice,
        );
        assert!(cards[0].cancelled);
        // The author's does.
        let cancelled = [posted.clone(), cancel(&alice, &target, 3)];
        assert!(project(&cancelled, &alice)[0].cancelled);
        // One that stands before the revision it would cancel does not.
        let revised = event(
            "e2",
            &alice,
            "meet",
            &timed("Meetup again", 6_000, None),
            200,
            4,
        );
        let cards = project(
            &[posted.clone(), cancel(&alice, &target, 3), revised.clone()],
            &alice,
        );
        assert!(!cards[0].cancelled);
        assert_eq!(cards[0].definition.title, "Meetup again");
        // And cancelled once more after it.
        let again = project(std::slice::from_ref(&revised), &alice)[0].target();
        let cards = project(
            &[
                posted,
                cancel(&alice, &target, 3),
                revised,
                cancel(&alice, &again, 5),
            ],
            &alice,
        );
        assert!(cards[0].cancelled);
        // A kind-5 message with no address is a deleted message, not this.
        assert_eq!(
            parse_cancellation(KIND_DELETION, &tags(&[("e", "e1"), ("k", "9")])),
            None
        );
        assert_eq!(
            parse_cancellation(KIND_DELETION, &tags(&[("a", "30023:abc:meet")])),
            None
        );
    }

    #[test]
    fn each_member_has_one_answer_and_the_latest_stands() {
        let (alice, bob, carol) = (pk('a'), pk('b'), pk('c'));
        let posted = event("e1", &alice, "meet", &timed("Meetup", 5_000, None), 100, 1);
        let target = project(std::slice::from_ref(&posted), &alice)[0].target();
        let written = rsvp_tags(&target, Rsvp::Tentative);
        assert_eq!(written[0], ["a".to_owned(), format!("31923:{alice}:meet")]);
        assert_eq!(written[2], ["d", "rsvp-meet"]);
        assert_eq!(written[3], ["status", "tentative"]);
        assert_eq!(written[4], ["p".to_owned(), alice.clone()]);

        let messages = [
            // An answer that arrives before its event is kept for it.
            answer(&carol, &target, Rsvp::Declined, 90, 0),
            posted,
            answer(&bob, &target, Rsvp::Accepted, 110, 2),
            answer(&bob, &target, Rsvp::Tentative, 120, 3),
            // Written earlier on another device of Bob's, arriving late.
            answer(&bob, &target, Rsvp::Declined, 105, 4),
            answer(&alice, &target, Rsvp::Accepted, 130, 5),
            // Not an answer: an unknown status, and no address.
            Message {
                tags: tags(&[("a", &target.coordinate()), ("status", "perhaps")]),
                ..answer(&carol, &target, Rsvp::Accepted, 140, 6)
            },
            Message {
                tags: tags(&[("status", "accepted")]),
                ..answer(&carol, &target, Rsvp::Accepted, 150, 7)
            },
        ];
        let cards = project(&messages, &bob);
        let card = &cards[0];
        assert_eq!(
            card.going.iter().map(|a| &a.pubkey).collect::<Vec<_>>(),
            [&alice]
        );
        assert_eq!(
            card.maybe.iter().map(|a| &a.pubkey).collect::<Vec<_>>(),
            [&bob]
        );
        assert_eq!(
            card.declined.iter().map(|a| &a.pubkey).collect::<Vec<_>>(),
            [&carol]
        );
        assert_eq!(card.my_status, Some(Rsvp::Tentative));
        assert_eq!(card.answered(Rsvp::Accepted).len(), 1);
        assert_eq!(project(&messages, &pk('d'))[0].my_status, None);
        for status in Rsvp::ALL {
            assert_eq!(Rsvp::from_wire(status.wire()), Some(status));
        }
        assert_eq!(Rsvp::from_wire("Accepted"), None);
    }

    #[test]
    fn an_address_names_an_event_and_nothing_else() {
        let alice = pk('a');
        assert_eq!(
            parse_coordinate(&format!("31922:{}:meet-1", alice.to_ascii_uppercase())),
            Some((31922, alice.clone(), "meet-1".to_owned()))
        );
        for bad in [
            format!("31925:{alice}:meet"),
            format!("31923:{alice}"),
            format!("31923:{alice}:a:b"),
            format!("31923:{alice}:"),
            "31923:abc:meet".to_owned(),
            format!("x:{alice}:meet"),
        ] {
            assert_eq!(parse_coordinate(&bad), None, "{bad}");
        }
        let d = new_identifier();
        assert_eq!(d.len(), 32);
        assert!(is_identifier(&d));
        assert_ne!(d, new_identifier());
    }
}
