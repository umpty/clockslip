//! The calendar expressions of systemd timers.

mod notation;
mod old;

use std::rc::Rc;

use crate::civil::{DAY, Date, HOUR, MINUTE};
use crate::cron::{Refused, Unit};
use crate::engine::{Calendar, Habit, LeftOut, Repeated, Run, Runs};
use crate::zone::{LAST_YEAR, Zone, Zones};

const FIRST_YEAR: i64 = 1970;
/// Bits of the days of the week, Sunday in the lowest.
const EVERY_WEEKDAY: u8 = 0x7f;

/// One part of a list: a value, a range, or a value that is repeated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Component {
    pub start: i64,
    pub stop: Option<i64>,
    pub repeat: i64,
}

/// A part of the expression. Nothing stands for every value.
pub type Components = Option<Vec<Component>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expression {
    weekdays: u8,
    year: Components,
    pub month: Components,
    pub day: Components,
    /// Whether the days count from the end of the month.
    pub from_end: bool,
    pub hour: Components,
    pub minute: Components,
    microsecond: Components,
}

/// The clock that an expression goes by.
#[derive(Debug, Clone)]
pub enum Clock {
    /// The zone of the machine, or the one that is named.
    Zone(Rc<Zone>),
    /// The zone of the machine as long as it has winter or summer time, which
    /// is what an abbreviation such as CET means.
    Season { zone: Rc<Zone>, summer: bool },
}

/// Reads an expression, and the clock that it names.
pub fn read(text: &str, machine: &Rc<Zone>, zones: &Zones) -> Result<(Expression, Clock), Refused> {
    let (text, clock) = notation::split_clock(text, machine, zones);
    if text.is_empty() {
        return Err(Refused("it is empty".to_owned()));
    }
    let mut expression = match notation::named(text) {
        Some(expression) => expression,
        None => notation::parse(text)?,
    };
    expression.normalize();
    expression.check()?;
    let clock = if text.contains('@') {
        Clock::Zone(Rc::new(Zone::utc()))
    } else {
        clock
    };
    Ok((expression, clock))
}

impl Expression {
    fn normalize(&mut self) {
        for component in self.year.iter_mut().flatten() {
            component.start = full_year(component.start);
            component.stop = component.stop.map(full_year);
        }
        self.from_end &= self.day.is_some();
        for components in [
            &mut self.year,
            &mut self.month,
            &mut self.day,
            &mut self.hour,
            &mut self.minute,
            &mut self.microsecond,
        ]
        .into_iter()
        .flatten()
        {
            components.iter_mut().for_each(shorten);
            components.sort_unstable();
            components.dedup();
        }
    }

    fn check(&self) -> Result<(), Refused> {
        for (name, components, low, high) in [
            ("year", &self.year, FIRST_YEAR, LAST_YEAR),
            ("month", &self.month, 1, 12),
            ("day", &self.day, 1, 31),
            ("hour", &self.hour, 0, 23),
            ("minute", &self.minute, 0, 59),
            ("second", &self.microsecond, 0, MINUTE - 1),
        ] {
            let from_end = self.from_end && name == "day";
            let mut high = high;
            for component in components.iter().flatten() {
                if from_end {
                    // systemd takes these days off again for each part of a list.
                    high -= 3;
                }
                fits(name, component, low, high, from_end)?;
            }
        }
        Ok(())
    }

    fn matches_weekday(&self, date: Date) -> bool {
        self.weekdays & (1 << date.weekday()) != 0
    }

    fn next_day(&self, date: Date) -> Option<i64> {
        let Some(days) = &self.day else {
            return Some(date.day);
        };
        if !self.from_end {
            return first_from(days, date.day);
        }
        let last = date.days_in_month();
        let counted: Vec<Component> = days
            .iter()
            .map(|component| {
                let start = last + 1 - component.start;
                let stop = component.stop.map(|stop| last + 1 - stop);
                Component {
                    start: stop.unwrap_or(start),
                    stop: stop.map(|_| start),
                    repeat: component.repeat,
                }
            })
            .collect();
        first_from(&counted, date.day)
    }

    /// The first matching time of a day, counting from a time of it.
    fn next_time(&self, from: i64) -> Option<i64> {
        let (mut hour, mut minute, mut rest) = (from / HOUR, from % HOUR / MINUTE, from % MINUTE);
        loop {
            let found = next_value(self.hour.as_ref(), hour).filter(|hour| *hour < 24)?;
            if found > hour {
                (hour, minute, rest) = (found, 0, 0);
            }
            let found = next_value(self.minute.as_ref(), minute).filter(|minute| *minute < 60);
            let Some(found) = found else {
                (hour, minute, rest) = (hour + 1, 0, 0);
                continue;
            };
            if found > minute {
                (minute, rest) = (found, 0);
            }
            let found = next_value(self.microsecond.as_ref(), rest).filter(|rest| *rest < MINUTE);
            let Some(found) = found else {
                (minute, rest) = (minute + 1, 0);
                continue;
            };
            return Some(hour * HOUR + minute * MINUTE + found);
        }
    }

    /// The first date from a date on whose year, month and day match.
    fn next_date(&self, mut date: Date, last: Date) -> Option<Date> {
        while date <= last {
            let year = next_value(self.year.as_ref(), date.year)?;
            if year > date.year {
                date = Date::new(year, 1, 1);
            }
            let month = next_value(self.month.as_ref(), date.month).filter(|month| *month <= 12);
            let Some(month) = month else {
                date = Date::new(date.year + 1, 1, 1);
                continue;
            };
            if month > date.month {
                date = Date::new(date.year, month, 1);
            }
            let day = self
                .next_day(date)
                .filter(|day| *day <= date.days_in_month());
            let Some(day) = day else {
                date = date.next_month();
                continue;
            };
            date.day = day;
            if self.matches_weekday(date) {
                return Some(date);
            }
            date = Date::from_days(date.days() + 1);
        }
        None
    }
}

/// Two digits stand for a year from 1970 to 2069.
fn full_year(year: i64) -> i64 {
    match year {
        0..70 => year + 2000,
        70..100 => year + 1900,
        _ => year,
    }
}

/// Ends a range at its last value, and drops a repetition that never comes.
fn shorten(component: &mut Component) {
    let Some(stop) = component.stop else { return };
    let Component { start, repeat, .. } = *component;
    if stop > start && repeat > 0 {
        component.stop = Some(stop - (stop - start) % repeat);
    }
    if start == stop || (stop > start && repeat > 0 && start + repeat > stop) {
        component.repeat = 0;
        component.stop = None;
    }
}

fn fits(
    name: &str,
    component: &Component,
    low: i64,
    high: i64,
    from_end: bool,
) -> Result<(), Refused> {
    let Component {
        start,
        stop,
        repeat,
    } = *component;
    let reason = if [Some(start), stop]
        .iter()
        .flatten()
        .any(|end| !(low..=high).contains(end))
    {
        let shown = if high == MINUTE - 1 { 59 } else { high };
        format!("a {name} has to be from {low} to {shown}")
    } else if stop.is_some_and(|stop| start > stop) {
        format!("the range of the {name} from {start} is backwards")
    } else if repeat > high - low
        || (stop.is_none() && from_end && start - repeat < low)
        || (stop.is_none() && !from_end && start + repeat > high)
    {
        format!("the step of the {name} is so large that it is never taken")
    } else {
        return Ok(());
    };
    Err(Refused(reason))
}

fn first_from(components: &[Component], value: i64) -> Option<i64> {
    components
        .iter()
        .filter_map(|component| {
            let Component {
                start,
                stop,
                repeat,
            } = *component;
            if start >= value {
                return Some(start);
            }
            let steps = (value - start + repeat - 1).checked_div(repeat)?;
            let next = start + steps * repeat;
            stop.is_none_or(|stop| next <= stop).then_some(next)
        })
        .min()
}

fn next_value(components: Option<&Vec<Component>>, value: i64) -> Option<i64> {
    components.map_or(Some(value), |components| first_from(components, value))
}

impl Calendar for Expression {
    fn next(&self, from: i64, until: i64) -> Option<i64> {
        let last = Date::of(until - 1);
        let start = Date::of(from);
        let mut date = self.next_date(start, last)?;
        let mut time = if date == start {
            from.rem_euclid(DAY)
        } else {
            0
        };
        loop {
            if let Some(time) = self.next_time(time) {
                let found = date.midnight() + time;
                return (found < until).then_some(found);
            }
            date = self.next_date(Date::from_days(date.days() + 1), last)?;
            time = 0;
        }
    }

    fn every_hour(&self) -> bool {
        (0..24).all(|hour| next_value(self.hour.as_ref(), hour) == Some(hour))
    }
}

/// The runs. systemd looks for the next local time that is later than the one
/// on the clock, so an hour that is left out loses its runs, and an hour that
/// is repeated has none the second time.
pub fn runs(
    expression: Expression,
    clock: &Clock,
    after: i64,
) -> impl Iterator<Item = Run> + use<> {
    let habit = Habit {
        left_out: LeftOut::LostToLanding,
        repeated: Repeated::OnceFromStart,
        limit: i64::MAX,
    };
    let (zone, end) = match clock {
        Clock::Zone(zone) => (zone, i64::MAX),
        Clock::Season { zone, summer } => {
            let span = &zone.spans()[zone.span_at(after)];
            let end = if span.summer == *summer { span.end } else { 0 };
            (zone, end)
        }
    };
    Runs::new(expression, Rc::clone(zone), habit, after).take_while(move |run| run.at < end)
}

/// The units of a time span, in seconds. A number alone is in seconds.
const TIME_UNITS: [(&[&str], f64); 8] = [
    (&["usec", "us"], 1e-6),
    (&["msec", "ms"], 1e-3),
    (&["seconds", "second", "sec", "s", ""], 1.0),
    (&["minutes", "minute", "min", "m"], 60.0),
    (&["hours", "hour", "hr", "h"], 3600.0),
    (&["days", "day", "d"], 86_400.0),
    (&["weeks", "week", "w"], 604_800.0),
    (&["months", "month", "M"], 2_629_800.0),
];

/// Reads a time span such as `1h 30min`, in seconds.
pub fn time_span(text: &str) -> Option<u64> {
    let mut rest = text.trim();
    let mut total = 0.0;
    if rest.is_empty() {
        return None;
    }
    while !rest.is_empty() {
        let split = |rest: &str, inside: fn(char) -> bool| {
            rest.find(|character| !inside(character))
                .unwrap_or(rest.len())
        };
        let (number, after) = rest.split_at(split(rest, |c| c.is_ascii_digit() || c == '.'));
        let after = after.trim_start();
        let (unit, after) = after.split_at(split(after, |c| c.is_ascii_alphabetic()));
        let number: f64 = number.parse().ok()?;
        let (_, seconds) = TIME_UNITS.iter().find(|(names, _)| names.contains(&unit))?;
        total += number * seconds;
        rest = after.trim_start();
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a number that is too large becomes the largest one"
    )]
    Some(total as u64)
}

/// The values below 64 that a list of components matches, as a set of bits.
pub fn bits(components: &[Component]) -> u64 {
    let matches = |value: &i64| first_from(components, *value) == Some(*value);
    (0..64)
        .filter(matches)
        .fold(0, |set, value| set | 1 << value)
}

/// The step that a unit is repeated with up to its end: the first value and the
/// step.
pub fn open_step(components: &Components) -> Option<(i64, i64)> {
    let [component] = components.as_deref()? else {
        return None;
    };
    let Component { start, repeat, .. } = *component;
    (component.stop.is_none() && repeat > 0).then_some((start, repeat))
}

/// A timer that versions of systemd from before December 2026 end.
pub struct Ended {
    /// The run after which they find no other. Nothing when there is none
    /// before the end.
    pub last: Option<i64>,
    /// The part whose step has no end, and how to write it.
    pub part: &'static str,
    pub instead: String,
}

/// Finds the first time in the years ahead at which those versions end a timer.
pub fn ended(expression: &Expression, zone: &Rc<Zone>, after: i64, ahead: i64) -> Option<Ended> {
    let parts = [
        ("month", &expression.month, 12),
        ("day", &expression.day, 31),
        ("hour", &expression.hour, 23),
        ("minute", &expression.minute, 59),
    ];
    let steps = |components: &Components| {
        let mut own = components.iter().flatten();
        own.find(|own| own.stop.is_none() && own.repeat > 0)
            .copied()
    };
    let steps: Vec<_> = parts
        .into_iter()
        .filter_map(|(name, components, highest)| Some((name, steps(components)?, highest)))
        .collect();
    if steps.is_empty() {
        return None;
    }
    let mut known = None;
    for start in starts_of_days(zone, after, after + ahead) {
        let last = last_run(expression, zone, after, start);
        let from = last.unwrap_or(after);
        if known == Some(from) || old::search(expression, zone, from) != old::End::Lost {
            known = Some(from);
            continue;
        }
        let repaired = |name: &str, highest| {
            let mut expression = expression.clone();
            let components = match name {
                "month" => &mut expression.month,
                "day" => &mut expression.day,
                "hour" => &mut expression.hour,
                _ => &mut expression.minute,
            };
            *components = old::closed(components, highest);
            old::search(&expression, zone, from) != old::End::Lost
        };
        let cause = steps
            .iter()
            .find(|(name, _, highest)| repaired(name, *highest));
        let (name, step, highest) = cause.unwrap_or(&steps[0]);
        return Some(Ended {
            last,
            part: name,
            instead: format!("{}..{highest}/{}", step.start, step.repeat),
        });
    }
    None
}

/// The midnights at which a step can go wrong: before a jump of the clock, and
/// before each month.
fn starts_of_days(zone: &Zone, after: i64, until: i64) -> Vec<i64> {
    let jumps = zone
        .spans()
        .windows(2)
        .filter(|pair| pair[1].offset > pair[0].offset);
    let days = jumps.map(|pair| Date::of(pair[0].local_end()).midnight());
    let first = Date::of(zone.local(after));
    let months = std::iter::successors(Some(first.next_month()), |month| Some(month.next_month()));
    let months = months
        .map(Date::midnight)
        .take_while(|month| *month < until);
    let mut starts: Vec<i64> = days
        .chain(months)
        .map(|local| zone.instant(local))
        .filter(|start| (after..until).contains(start))
        .collect();
    starts.sort_unstable();
    starts.dedup();
    starts
}

/// The last run before an instant, when it is later than `after`.
fn last_run(expression: &Expression, zone: &Rc<Zone>, after: i64, before: i64) -> Option<i64> {
    let clock = Clock::Zone(Rc::clone(zone));
    [HOUR, DAY, 32 * DAY, 367 * DAY, i64::MAX]
        .into_iter()
        .find_map(|back| {
            let from = after.max(before.saturating_sub(back));
            let runs = runs(expression.clone(), &clock, from).map(|run| run.at);
            runs.take_while(|at| *at < before).last()
        })
}

/// The unit of cron that matches a part of the expression, to compare steps.
pub fn units(expression: &Expression) -> [(Unit, &Components); 4] {
    [
        (Unit::Minute, &expression.minute),
        (Unit::Hour, &expression.hour),
        (Unit::DayOfMonth, &expression.day),
        (Unit::Month, &expression.month),
    ]
}
