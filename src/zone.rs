//! Time zones as a list of spans in which the clock differs from UTC by the
//! same amount.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use jiff::Timestamp;
use jiff::tz::{Dst, TimeZone, TimeZoneDatabase};

use crate::civil::{Date, SECOND};

/// Times before this year and after [`LAST_YEAR`] are not answered.
pub const FIRST_YEAR: i64 = 2000;
pub const LAST_YEAR: i64 = 2199;

/// The time between two changes of the clock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    /// The first instant, in microseconds since 1970 in UTC.
    pub start: i64,
    /// The first instant after it.
    pub end: i64,
    /// What to add to an instant to get the local time.
    pub offset: i64,
    pub summer: bool,
    abbreviation: String,
}

impl Span {
    /// The local time at which the span ends.
    pub fn local_end(&self) -> i64 {
        self.end + self.offset
    }

    /// The local time at which the span starts.
    pub fn local_start(&self) -> i64 {
        self.start + self.offset
    }
}

#[derive(Debug)]
pub struct Zone {
    name: String,
    spans: Vec<Span>,
}

impl Zone {
    fn new(name: String, zone: &TimeZone) -> Self {
        let start = Date::new(FIRST_YEAR, 1, 1).midnight();
        let end = Date::new(LAST_YEAR + 1, 1, 1).midnight();
        let first = Timestamp::from_microsecond(start).unwrap_or_default();
        let info = zone.to_offset_info(first);
        let mut spans = vec![Span {
            start,
            end,
            offset: i64::from(info.offset().seconds()) * SECOND,
            summer: info.dst() == Dst::Yes,
            abbreviation: info.abbreviation().to_owned(),
        }];
        for change in zone.following(first) {
            let at = change.timestamp().as_microsecond();
            if at >= end {
                break;
            }
            let offset = i64::from(change.offset().seconds()) * SECOND;
            let Some(last) = spans.last_mut() else { break };
            if last.offset == offset {
                continue;
            }
            last.end = at;
            spans.push(Span {
                start: at,
                end,
                offset,
                summer: change.dst() == Dst::Yes,
                abbreviation: change.abbreviation().to_owned(),
            });
        }
        Self { name, spans }
    }

    pub fn utc() -> Self {
        Self::new("UTC".to_owned(), &TimeZone::UTC)
    }

    /// A zone in the notation of POSIX, such as `CET-1CEST,M3.5.0,M10.5.0/3`.
    pub fn posix(rule: &str) -> Option<Self> {
        let zone = TimeZone::posix(rule).ok()?;
        Some(Self::new(rule.to_owned(), &zone))
    }

    /// The zone of this machine, and UTC when it has none.
    pub fn of_this_machine() -> Self {
        let zone = TimeZone::system();
        if zone.is_unknown() {
            return Self::utc();
        }
        let name = zone.iana_name().unwrap_or("local time").to_owned();
        Self::new(name, &zone)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The spans in the order of time. There is always at least one.
    pub fn spans(&self) -> &[Span] {
        &self.spans
    }

    /// The position of the span that holds an instant, or of the nearest one.
    pub fn span_at(&self, instant: i64) -> usize {
        self.spans
            .partition_point(|span| span.start <= instant)
            .saturating_sub(1)
    }

    pub fn offset_at(&self, instant: i64) -> i64 {
        self.spans[self.span_at(instant)].offset
    }

    pub fn local(&self, instant: i64) -> i64 {
        instant + self.offset_at(instant)
    }

    /// The first instant at which the clock shows a local time or a later one.
    pub fn instant(&self, local: i64) -> i64 {
        let span = self.spans.iter().find(|span| local < span.local_end());
        span.map_or(local, |span| span.start.max(local - span.offset))
    }

    /// The instants at which the clock shows a local time: none, one or two.
    pub fn instants(&self, local: i64) -> Vec<i64> {
        let near = self.span_at(local);
        let spans = &self.spans[near.saturating_sub(1)..self.spans.len().min(near + 2)];
        let instants = spans.iter().map(|span| (span, local - span.offset));
        let shown = instants.filter(|(span, instant)| (span.start..span.end).contains(instant));
        shown.map(|(_, instant)| instant).collect()
    }

    /// The last abbreviation in use for winter or summer time, such as CET.
    pub fn abbreviation(&self, summer: bool) -> Option<&str> {
        let recent = &self.spans[..self.spans.len().min(80)];
        let span = recent.iter().rev().find(|span| span.summer == summer)?;
        Some(&span.abbreviation)
    }
}

/// A name that is not in the time zone database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownZone {
    /// The same name in the spelling that exists.
    pub spelling: Option<String>,
}

impl UnknownZone {
    /// Says what is wrong with the name.
    pub fn describe(&self, name: &str) -> String {
        let right = self.spelling.as_ref();
        let right = right.map_or(String::new(), |right| format!(". It is {right}"));
        format!("there is no time zone {name:?}{right}")
    }
}

/// The time zone database, with every zone read once.
pub struct Zones {
    database: TimeZoneDatabase,
    found: RefCell<BTreeMap<String, Result<Rc<Zone>, UnknownZone>>>,
}

impl Zones {
    /// The database of the system, or the one in this program where there is
    /// none.
    pub fn system() -> Self {
        Self::new(TimeZoneDatabase::from_env())
    }

    /// The database in this program.
    pub fn bundled() -> Self {
        Self::new(TimeZoneDatabase::bundled())
    }

    fn new(database: TimeZoneDatabase) -> Self {
        Self {
            database,
            found: RefCell::default(),
        }
    }

    /// Finds a zone by its exact name. Some systems leave out old names, and the
    /// answer has to be the same on every machine, so these come from the program. The systems read a file of this name,
    /// so another case is another name to them.
    pub fn find(&self, name: &str) -> Result<Rc<Zone>, UnknownZone> {
        self.found
            .borrow_mut()
            .entry(name.to_owned())
            .or_insert_with(|| self.read(name))
            .clone()
    }

    fn read(&self, name: &str) -> Result<Rc<Zone>, UnknownZone> {
        let unknown = |spelling| Err(UnknownZone { spelling });
        let zone = self.database.get(name);
        let Ok(zone) = zone.or_else(|_| TimeZoneDatabase::bundled().get(name)) else {
            return unknown(None);
        };
        match zone.iana_name() {
            Some(known) if known != name => unknown(Some(known.to_owned())),
            _ => Ok(Rc::new(Zone::new(name.to_owned(), &zone))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::civil::HOUR;

    #[test]
    fn splits_a_zone_where_the_clock_changes() {
        let zone = Zones::bundled().find("Europe/Berlin").unwrap();
        let change = Date::new(2027, 3, 28).midnight() + HOUR;
        let summer = &zone.spans()[zone.span_at(change)];
        assert_eq!((summer.start, summer.offset), (change, 2 * HOUR));
        assert_eq!(zone.offset_at(change - 1), HOUR);
        assert_eq!(zone.abbreviation(false), Some("CET"));
        assert_eq!(zone.abbreviation(true), Some("CEST"));
        let quarter_past = |day| Date::new(2027, 10, day).midnight() + 9 * HOUR / 4;
        assert_eq!(zone.instants(quarter_past(30)).len(), 1);
        let twice = zone.instants(quarter_past(31));
        assert_eq!((twice.len(), twice[1] - twice[0]), (2, HOUR));
        assert_eq!(zone.instants(change + HOUR), [0; 0]);
        assert_eq!(Zone::utc().spans().len(), 1);
        assert_eq!(Zone::utc().abbreviation(true), None);
    }

    #[test]
    fn a_name_in_another_case_is_unknown() {
        let zones = Zones::bundled();
        let spelling = Some("Europe/Berlin".to_owned());
        assert_eq!(
            zones.find("europe/berlin").unwrap_err(),
            UnknownZone { spelling }
        );
        assert_eq!(
            zones.find("Mars/Base").unwrap_err(),
            UnknownZone { spelling: None }
        );
    }

    #[test]
    fn a_name_that_the_machine_leaves_out_is_known() {
        let zones = Zones::new(TimeZoneDatabase::none());
        let zone = zones.find("US/Eastern").unwrap();
        assert_eq!(zone.name(), "US/Eastern");
        assert!(zones.find("Mars/Base").is_err());
    }

    #[test]
    fn reads_the_notation_of_posix() {
        let zones = Zones::bundled();
        let zone = Zone::posix("CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
        let berlin = zones.find("Europe/Berlin").unwrap();
        let day = Date::new(2027, 7, 1).midnight();
        assert_eq!(zone.offset_at(day), berlin.offset_at(day));
        assert!(Zone::posix("Mars/Base").is_none());
    }
}
