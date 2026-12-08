//! A group's calendar events as the conversation and the Events tab show
//! them, and the form an event is written in.

use chrono::{Local, NaiveDate, NaiveTime, TimeZone};

/// A member's answer to an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Answer {
    Going,
    Maybe,
    CantGo,
}

impl Answer {
    pub const ALL: [Self; 3] = [Self::Going, Self::Maybe, Self::CantGo];

    pub fn label(self) -> &'static str {
        match self {
            Self::Going => "Going",
            Self::Maybe => "Maybe",
            Self::CantGo => "Can't go",
        }
    }
}

/// One event as it stands: its latest version, who answered what, and
/// whether its author cancelled it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CalendarEvent {
    /// Its address in the group, which every command about it names.
    pub coordinate: String,
    pub title: String,
    pub description: String,
    pub location: String,
    pub link: Option<String>,
    /// Whole days, belonging to no time zone.
    pub all_day: bool,
    /// When a timed event starts and, if it says, ends, in Unix seconds.
    /// Neither is set for an all-day event.
    pub start: u64,
    pub end: Option<u64>,
    /// The first and last day it covers: as its author wrote them for an
    /// all-day event, and in this device's time zone for a timed one.
    pub first_day: NaiveDate,
    pub last_day: NaiveDate,
    /// It has been changed since it was first posted.
    pub edited: bool,
    pub cancelled: bool,
    /// This account posted it, and may change and cancel it.
    pub own: bool,
    /// Who posted it, by the name shown for them.
    pub author: String,
    /// Who answered, by the names shown for them, in the order they did.
    pub going: Vec<String>,
    pub maybe: Vec<String>,
    pub declined: Vec<String>,
    /// This account's answer.
    pub mine: Option<Answer>,
}

/// An event in the list of what is coming up in every group: the event,
/// and the row of its group's conversation that shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub event: std::sync::Arc<CalendarEvent>,
    pub item: String,
}

impl CalendarEvent {
    /// The first and last local day of a timed event.
    pub fn local_days(start: u64, end: Option<u64>) -> (NaiveDate, NaiveDate) {
        days_in(&Local, start, end)
    }

    pub fn answered(&self, answer: Answer) -> &[String] {
        match answer {
            Answer::Going => &self.going,
            Answer::Maybe => &self.maybe,
            Answer::CantGo => &self.declined,
        }
    }

    /// When it is, in words: `Tomorrow at 18:00 – 20:00`, `24 December
    /// 2026`, `30 December 2026 – 2 January 2027`.
    pub fn when(&self, now: u64, twelve_hour: bool) -> String {
        if !self.all_day {
            return crate::clock::event(self.start, self.end, now, twelve_hour);
        }
        let first = crate::clock::date_text(self.first_day);
        if self.last_day > self.first_day {
            format!("{first} – {}", crate::clock::date_text(self.last_day))
        } else {
            first
        }
    }

    /// It has ended: a timed event's end, or its start when it states none,
    /// is past, or an all-day event's last day is before today here.
    pub fn is_over(&self, now: u64) -> bool {
        if self.all_day {
            crate::clock::date(now).is_some_and(|today| self.last_day < today)
        } else {
            self.end.unwrap_or(self.start) < now
        }
    }
}

fn days_in<Tz: TimeZone>(zone: &Tz, start: u64, end: Option<u64>) -> (NaiveDate, NaiveDate) {
    let day = |seconds: u64| {
        zone.timestamp_opt(i64::try_from(seconds).unwrap_or(0), 0)
            .single()
            .map(|at| at.date_naive())
            .unwrap_or_default()
    };
    let first = day(start);
    // The end is not part of the event: one that ends at midnight does not
    // reach into the day that starts then.
    let last = end
        .filter(|end| *end > start)
        .map_or(first, |end| day(end - 1));
    (first, last.max(first))
}

/// When an event being written happens, once its form's fields are read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventTime {
    /// Whole days: the first, and the last when it is another, as
    /// `YYYY-MM-DD`.
    AllDay { first: String, last: Option<String> },
    /// From one moment to another, in Unix seconds.
    Timed { start: i64, end: Option<i64> },
}

/// The event form's fields, as typed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EventForm {
    pub title: String,
    pub all_day: bool,
    /// `YYYY-MM-DD`.
    pub start_date: String,
    /// `18:30` or `6:30 pm`. Not read for an all-day event.
    pub start_time: String,
    /// The last day of an all-day event, or the day a timed one ends when
    /// that is not the day it starts. May be empty.
    pub end_date: String,
    /// May be empty: the event is then a moment.
    pub end_time: String,
    pub location: String,
    pub link: String,
    pub description: String,
}

/// A date as the form takes it: `2026-12-24`.
pub fn parse_date(text: &str) -> Option<NaiveDate> {
    let text = text.trim();
    let digits =
        |part: &str, len: usize| part.len() == len && part.bytes().all(|b| b.is_ascii_digit());
    let mut parts = text.split('-');
    let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || !digits(year, 4) || !digits(month, 2) || !digits(day, 2) {
        return None;
    }
    NaiveDate::from_ymd_opt(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?)
}

/// A time of day as the form takes it: `18:30`, `9:05`, `6:30 pm`, `6pm`.
pub fn parse_time(text: &str) -> Option<NaiveTime> {
    let text = text.trim().to_ascii_lowercase();
    let (clock, half) = if let Some(rest) = text.strip_suffix("am") {
        (rest.trim_end(), Some(false))
    } else if let Some(rest) = text.strip_suffix("pm") {
        (rest.trim_end(), Some(true))
    } else {
        (text.as_str(), None)
    };
    let (hours, minutes) = match clock.split_once([':', '.']) {
        Some((hours, minutes)) => (hours, minutes),
        // An hour alone needs its half of the day said: `6pm`, not `6`.
        None if half.is_some() => (clock, "00"),
        None => return None,
    };
    let number = |part: &str, most: usize| -> Option<u32> {
        ((1..=most).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit()))
            .then(|| part.parse().ok())
            .flatten()
    };
    let hours = number(hours, 2)?;
    let minutes = (minutes.len() == 2).then(|| number(minutes, 2)).flatten()?;
    let hours = match half {
        None => hours,
        Some(_) if !(1..=12).contains(&hours) => return None,
        Some(false) => hours % 12,
        Some(true) => hours % 12 + 12,
    };
    NaiveTime::from_hms_opt(hours, minutes, 0)
}

impl EventForm {
    /// The form for an event that exists, to change it: its days and times
    /// as this device's clock has them.
    pub fn of(event: &CalendarEvent) -> Self {
        let clock = |seconds: u64| {
            Local
                .timestamp_opt(i64::try_from(seconds).unwrap_or(0), 0)
                .single()
        };
        let day = |date: NaiveDate| date.format("%Y-%m-%d").to_string();
        let (start_time, end_date, end_time) = if event.all_day {
            let last = (event.last_day > event.first_day).then(|| day(event.last_day));
            (String::new(), last.unwrap_or_default(), String::new())
        } else {
            let time = |seconds: u64| {
                clock(seconds).map_or_else(String::new, |at| at.format("%H:%M").to_string())
            };
            let ends = event.end.filter(|end| *end > event.start);
            let end_day = ends
                .and_then(clock)
                .map(|at| at.date_naive())
                .filter(|date| *date != event.first_day);
            (
                time(event.start),
                end_day.map(day).unwrap_or_default(),
                ends.map(time).unwrap_or_default(),
            )
        };
        Self {
            title: event.title.clone(),
            all_day: event.all_day,
            start_date: day(event.first_day),
            start_time,
            end_date,
            end_time,
            location: event.location.clone(),
            link: event.link.clone().unwrap_or_default(),
            description: event.description.clone(),
        }
    }

    /// When the form says the event is, by this device's clock, or what is
    /// wrong with what was typed.
    pub fn time(&self) -> Result<EventTime, String> {
        self.time_in(&Local)
    }

    fn time_in<Tz: TimeZone>(&self, zone: &Tz) -> Result<EventTime, String> {
        const DATE: &str = "as 2026-12-24";
        const TIME: &str = "as 18:30 or 6:30 pm";
        let first =
            parse_date(&self.start_date).ok_or_else(|| format!("Give the start date {DATE}"))?;
        let end_date = match self.end_date.trim() {
            "" => None,
            typed => Some(parse_date(typed).ok_or_else(|| format!("Give the end date {DATE}"))?),
        };
        if end_date.is_some_and(|last| last < first) {
            return Err("The end date is before the start date".into());
        }
        let day = |date: NaiveDate| date.format("%Y-%m-%d").to_string();
        if self.all_day {
            return Ok(EventTime::AllDay {
                first: day(first),
                last: end_date.filter(|last| *last > first).map(day),
            });
        }
        let start_time =
            parse_time(&self.start_time).ok_or_else(|| format!("Give the start time {TIME}"))?;
        let end_time = match self.end_time.trim() {
            "" => None,
            typed => Some(parse_time(typed).ok_or_else(|| format!("Give the end time {TIME}"))?),
        };
        if end_time.is_none() && end_date.is_some() {
            return Err("Give the end a time too, or leave its date empty".into());
        }
        // A wall-clock time that the zone skips or has twice (when clocks
        // change) is taken at its earliest reading, or refused if skipped.
        let instant = |date: NaiveDate, time: NaiveTime| -> Result<i64, String> {
            zone.from_local_datetime(&date.and_time(time))
                .earliest()
                .map(|at| at.timestamp())
                .ok_or_else(|| "That time does not exist on that day: the clocks change".to_owned())
        };
        let start = instant(first, start_time)?;
        let end = end_time
            .map(|time| instant(end_date.unwrap_or(first), time))
            .transpose()?;
        if end.is_some_and(|end| end <= start) {
            return Err("The end has to be after the start".into());
        }
        Ok(EventTime::Timed { start, end })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{FixedOffset, Utc};

    fn form(start_date: &str, start_time: &str, end_date: &str, end_time: &str) -> EventForm {
        EventForm {
            title: "Meetup".into(),
            start_date: start_date.into(),
            start_time: start_time.into(),
            end_date: end_date.into(),
            end_time: end_time.into(),
            ..EventForm::default()
        }
    }

    #[test]
    fn dates_and_times_are_read_as_typed() {
        assert_eq!(
            parse_date(" 2026-12-24 "),
            NaiveDate::from_ymd_opt(2026, 12, 24)
        );
        for bad in [
            "2026-02-30",
            "24/12/2026",
            "2026-12",
            "2026-1-5",
            "tomorrow",
            "",
        ] {
            assert_eq!(parse_date(bad), None, "{bad}");
        }
        let at = |h, m| NaiveTime::from_hms_opt(h, m, 0);
        assert_eq!(parse_time("18:30"), at(18, 30));
        assert_eq!(parse_time("9:05"), at(9, 5));
        assert_eq!(parse_time("18.30"), at(18, 30));
        assert_eq!(parse_time("6:30 pm"), at(18, 30));
        assert_eq!(parse_time("6:30PM"), at(18, 30));
        assert_eq!(parse_time("6pm"), at(18, 0));
        assert_eq!(parse_time("12 am"), at(0, 0));
        assert_eq!(parse_time("12:15 pm"), at(12, 15));
        assert_eq!(parse_time("00:00"), at(0, 0));
        for bad in [
            "6", "24:00", "18:60", "13pm", "0am", "6:5", "six", "18:30:00", "",
        ] {
            assert_eq!(parse_time(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_timed_form_is_read_on_the_devices_clock() {
        let lisbon_winter = FixedOffset::east_opt(0).unwrap();
        let new_york = FixedOffset::west_opt(5 * 3600).unwrap();
        let read = form("2026-12-24", "18:00", "", "20:00").time_in(&lisbon_winter);
        assert_eq!(
            read,
            Ok(EventTime::Timed {
                start: 1_798_135_200,
                end: Some(1_798_142_400)
            })
        );
        // The same words five hours west are five hours later.
        let read = form("2026-12-24", "18:00", "", "").time_in(&new_york);
        assert_eq!(
            read,
            Ok(EventTime::Timed {
                start: 1_798_153_200,
                end: None
            })
        );
        // Past midnight needs the day it ends on.
        let overnight = form("2026-12-24", "22:00", "", "01:00").time_in(&Utc);
        assert_eq!(overnight, Err("The end has to be after the start".into()));
        let overnight = form("2026-12-24", "22:00", "2026-12-25", "01:00").time_in(&Utc);
        assert_eq!(
            overnight,
            Ok(EventTime::Timed {
                start: 1_798_149_600,
                end: Some(1_798_160_400)
            })
        );
        let err = |f: EventForm| f.time_in(&Utc).unwrap_err();
        assert!(err(form("", "18:00", "", "")).contains("start date"));
        assert!(err(form("2026-12-24", "", "", "")).contains("start time"));
        assert!(err(form("2026-12-24", "18:00", "", "later")).contains("end time"));
        assert!(err(form("2026-12-24", "18:00", "2026-12-25", "")).contains("a time too"));
        assert!(err(form("2026-12-24", "18:00", "2026-12-23", "19:00")).contains("before"));
        assert!(err(form("2026-12-24", "18:00", "", "18:00")).contains("after the start"));
    }

    #[test]
    fn an_all_day_form_names_its_first_and_last_day() {
        let all_day = |start: &str, end: &str| EventForm {
            all_day: true,
            ..form(start, "ignored", end, "ignored")
        };
        assert_eq!(
            all_day("2026-12-24", "").time_in(&Utc),
            Ok(EventTime::AllDay {
                first: "2026-12-24".into(),
                last: None
            })
        );
        assert_eq!(
            all_day("2026-12-30", "2027-01-02").time_in(&Utc),
            Ok(EventTime::AllDay {
                first: "2026-12-30".into(),
                last: Some("2027-01-02".into())
            })
        );
        // The same day twice is one day.
        assert_eq!(
            all_day("2026-12-24", "2026-12-24").time_in(&Utc),
            Ok(EventTime::AllDay {
                first: "2026-12-24".into(),
                last: None
            })
        );
        assert!(all_day("2026-12-24", "2026-12-23").time_in(&Utc).is_err());
    }

    #[test]
    fn a_timed_event_covers_the_days_it_touches_here() {
        let utc = Utc;
        let tokyo = FixedOffset::east_opt(9 * 3600).unwrap();
        let date = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        // 20:00 to 22:00 UTC on the 24th is the 25th in Tokyo.
        assert_eq!(
            days_in(&utc, 1_798_142_400, Some(1_798_149_600)),
            (date(2026, 12, 24), date(2026, 12, 24))
        );
        assert_eq!(
            days_in(&tokyo, 1_798_142_400, Some(1_798_149_600)),
            (date(2026, 12, 25), date(2026, 12, 25))
        );
        // Ending at midnight does not reach into the next day.
        assert_eq!(
            days_in(&utc, 1_798_149_600, Some(1_798_156_800)),
            (date(2026, 12, 24), date(2026, 12, 24))
        );
        assert_eq!(
            days_in(&utc, 1_798_149_600, Some(1_798_156_801)),
            (date(2026, 12, 24), date(2026, 12, 25))
        );
        assert_eq!(
            days_in(&utc, 1_798_142_400, None),
            (date(2026, 12, 24), date(2026, 12, 24))
        );
    }

    #[test]
    fn an_event_says_when_it_is_over() {
        let timed = CalendarEvent {
            start: 1_000,
            end: Some(2_000),
            ..CalendarEvent::default()
        };
        assert!(!timed.is_over(1_500));
        assert!(!timed.is_over(2_000));
        assert!(timed.is_over(2_001));
        let moment = CalendarEvent {
            start: 1_000,
            ..CalendarEvent::default()
        };
        assert!(moment.is_over(1_001));
        assert_eq!(moment.answered(Answer::Going), &[] as &[String]);
    }
}
