//! The schedules of Kubernetes, which reads and follows them with the cron
//! package that most Go programs use.

use std::rc::Rc;

use crate::civil::{DAY, Date, HOUR, MINUTE, SECOND};
use crate::cron::{Cron, Field, Range, Refused, Unit, shorthand};
use crate::engine::{Calendar, Kind, Run};
use crate::zone::Zone;

/// How many years ahead Kubernetes looks for the next run.
const YEARS_AHEAD: i64 = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Schedule {
    Cron(Box<Cron>),
    /// `@every`, with the duration as it was written.
    Every(String),
}

pub fn read(text: &str) -> Result<Schedule, Refused> {
    if text.contains("TZ") {
        return Err(Refused(
            "a schedule cannot name a time zone. Set timeZone instead".to_owned(),
        ));
    }
    if let Some(duration) = text.strip_prefix("@every ") {
        return if is_duration(duration) {
            Ok(Schedule::Every(duration.to_owned()))
        } else {
            Err(Refused(format!(
                "{duration:?} is not a duration such as 1h30m"
            )))
        };
    }
    if text.starts_with('@') {
        let fields = shorthand(text).ok_or_else(|| {
            Refused(format!(
                "{text} is not one of @yearly, @annually, @monthly, @weekly, @daily, @midnight, \
                 @hourly and @every"
            ))
        })?;
        return Cron::read(fields, field).map(|cron| Schedule::Cron(Box::new(cron)));
    }
    let fields: Vec<&str> = text.split_whitespace().collect();
    let fields = <[&str; 5]>::try_from(fields)
        .map_err(|fields| Refused(format!("it has {} instead of five fields", fields.len())))?;
    Cron::read(fields, field).map(|cron| Schedule::Cron(Box::new(cron)))
}

fn is_duration(text: &str) -> bool {
    let mut rest = text.strip_prefix(['+', '-']).unwrap_or(text);
    if rest == "0" {
        return true;
    }
    let mut parts = 0;
    while !rest.is_empty() {
        let number = rest
            .trim_start_matches(|character: char| character.is_ascii_digit() || character == '.');
        let digits = &rest[..rest.len() - number.len()];
        let units = ["ns", "us", "\u{b5}s", "\u{3bc}s", "ms", "s", "m", "h"];
        let unit = units.iter().find(|unit| {
            number
                .strip_prefix(**unit)
                .is_some_and(|rest| !rest.starts_with(char::is_alphabetic))
        });
        let (Some(unit), true, true) = (
            unit,
            digits.bytes().any(|byte| byte.is_ascii_digit()),
            digits.matches('.').count() < 2,
        ) else {
            return false;
        };
        rest = &number[unit.len()..];
        parts += 1;
    }
    parts > 0
}

/// Reads one field.
pub fn field(unit: Unit, text: &str) -> Result<Field, Refused> {
    let wrong = |reason: String| Refused(format!("{} {text}: {reason}", unit.name()));
    let mut ranges = Vec::new();
    let mut open = false;
    for part in text.split(',').filter(|part| !part.is_empty()) {
        let (range, is_open) = range(unit, part).map_err(wrong)?;
        ranges.push(range);
        open |= is_open;
    }
    Ok(Field::new(ranges, open))
}

fn range(unit: Unit, part: &str) -> Result<(Range, bool), String> {
    let (values, step) = match part.split_once('/') {
        Some((values, step)) => (values, Some(step)),
        None => (part, None),
    };
    let ends: Vec<&str> = values.split('-').collect();
    let every = matches!(ends[0], "*" | "?");
    let (low, mut high) = if every {
        (unit.lowest(), unit.highest())
    } else {
        match ends[..] {
            [only] => value(unit, only).map(|value| (value, value))?,
            [low, high] => (value(unit, low)?, value(unit, high)?),
            _ => return Err(format!("{part} has too many hyphens")),
        }
    };
    let step = match step {
        None => 1,
        Some(step) if step.contains('/') => return Err(format!("{part} has too many slashes")),
        Some(step) => {
            let step = number(step)?;
            if ends.len() == 1 {
                high = unit.highest();
            }
            step
        }
    };
    let (lowest, highest) = (unit.lowest(), unit.highest());
    for end in [low, high] {
        if !(lowest..=highest).contains(&end) {
            let sunday = if unit == Unit::DayOfWeek && end == 7 {
                ". Sunday is 0"
            } else {
                ""
            };
            return Err(format!("{end} is not from {lowest} to {highest}{sunday}"));
        }
    }
    if low > high {
        return Err(format!("the range from {low} to {high} is backwards"));
    }
    if step == 0 {
        return Err("the step has to be a number from 1".to_owned());
    }
    Ok((Range { low, high, step }, every && step == 1))
}

fn value(unit: Unit, text: &str) -> Result<u32, String> {
    unit.named(text).map_or_else(|| number(text), Ok)
}

fn number(text: &str) -> Result<u32, String> {
    let digits = text.strip_prefix('+').unwrap_or(text);
    let value = digits.parse().ok().filter(|_| !digits.starts_with('+'));
    value.ok_or_else(|| format!("{text:?} is not a value"))
}

/// The runs that the controller finds, one after the other.
///
/// It walks from field to field in steps of real hours and of whole days. In a
/// zone whose clock jumps by half an hour, or at midnight, that passes over
/// times that do exist. So this walks in the same steps.
#[derive(Debug)]
pub struct Runs {
    cron: Cron,
    zone: Rc<Zone>,
    last: Option<i64>,
}

impl Runs {
    pub fn new(cron: Cron, zone: Rc<Zone>, after: i64) -> Self {
        Self {
            last: cron.possible().then_some(after),
            cron,
            zone,
        }
    }

    /// The next run when the clock does not change on the way there, from the
    /// start of the month on. Then the steps of the walk do not matter.
    fn next_in_span(&self, after: i64) -> Option<i64> {
        let span = &self.zone.spans()[self.zone.span_at(after)];
        let local = after + span.offset;
        let date = Date::of(local);
        let month = Date::new(date.year, date.month, 1).midnight();
        let last = Date::new(date.year + YEARS_AHEAD, 1, 1).midnight();
        let until = span.local_end().min(last);
        let found = self.cron.next(local + 1, until)?;
        (month >= span.local_start()).then_some(found - span.offset)
    }

    fn next_after(&self, after: i64) -> Option<i64> {
        if let Some(found) = self.next_in_span(after) {
            return Some(found);
        }
        let mut walk = Walk {
            zone: &self.zone,
            at: after.div_euclid(SECOND) * SECOND + SECOND,
            aligned: false,
        };
        let last_year = walk.date().year + YEARS_AHEAD;
        while walk.date().year <= last_year {
            if self.advance(&mut walk) {
                return Some(walk.at);
            }
        }
        None
    }

    /// Goes to the next time at which every field matches, or stops at the
    /// first moment of a larger unit, from which the search starts again.
    fn advance(&self, walk: &mut Walk) -> bool {
        while !self.cron.month.has(walk.date().month) {
            let date = walk.date();
            walk.align(Date::new(date.year, date.month, 1).midnight());
            let date = walk.date();
            let same_day = date.next_month().midnight() + (date.day - 1) * DAY;
            walk.at = walk.instant_of(same_day + walk.local().rem_euclid(DAY));
            if walk.date().month == 1 {
                return false;
            }
        }
        while !self.cron.matches_day(walk.date()) {
            walk.align(walk.date().midnight());
            let today = walk.at;
            walk.at = walk.instant_of(walk.local() + DAY);
            let hour = walk.hour();
            if hour > 12 {
                walk.at += (24 - hour) * HOUR;
            } else {
                walk.at -= hour * HOUR;
            }
            if walk.at <= today {
                // The next day was left out, as in Samoa in 2011. Kubernetes would
                // search forever.
                walk.at = self.zone.spans()[self.zone.span_at(today)].end;
            }
            if walk.date().day == 1 {
                return false;
            }
        }
        while !self.cron.hour.has(walk.hour()) {
            walk.align(walk.local().div_euclid(HOUR) * HOUR);
            walk.at += HOUR;
            if walk.hour() == 0 {
                return false;
            }
        }
        while !self.cron.minute.has(walk.minute()) {
            if !walk.aligned {
                walk.aligned = true;
                walk.at = walk.at.div_euclid(MINUTE) * MINUTE;
            }
            walk.at += MINUTE;
            if walk.minute() == 0 {
                return false;
            }
        }
        while walk.local().rem_euclid(MINUTE) != 0 {
            walk.aligned = true;
            walk.at += SECOND;
            if walk.local().rem_euclid(MINUTE) == 0 {
                return false;
            }
        }
        true
    }
}

struct Walk<'a> {
    zone: &'a Zone,
    at: i64,
    /// Whether the smaller units were set to zero already.
    aligned: bool,
}

impl Walk<'_> {
    fn local(&self) -> i64 {
        self.zone.local(self.at)
    }

    fn date(&self) -> Date {
        Date::of(self.local())
    }

    fn hour(&self) -> i64 {
        self.local().rem_euclid(DAY) / HOUR
    }

    fn minute(&self) -> i64 {
        self.local().rem_euclid(HOUR) / MINUTE
    }

    fn align(&mut self, local: i64) {
        if !self.aligned {
            self.aligned = true;
            self.at = self.instant_of(local);
        }
    }

    /// The instant that Go takes for a local time that may not exist or come
    /// twice.
    fn instant_of(&self, local: i64) -> i64 {
        let spans = self.zone.spans();
        let guess = &spans[self.zone.span_at(local)];
        let instant = local - guess.offset;
        if (guess.start..guess.end).contains(&instant) {
            return instant;
        }
        local - self.zone.offset_at(instant)
    }
}

impl Iterator for Runs {
    type Item = Run;

    fn next(&mut self) -> Option<Run> {
        self.last = self.next_after(self.last?);
        let at = self.last?;
        let planned = self.zone.local(at);
        let span = self.zone.span_at(at);
        let again = span > 0 && planned < self.zone.spans()[span - 1].local_end();
        Some(Run {
            at,
            planned,
            kind: if again { Kind::Again } else { Kind::OnTime },
        })
    }
}
