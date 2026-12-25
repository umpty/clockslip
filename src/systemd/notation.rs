//! Takes calendar expressions apart.

use std::rc::Rc;

use super::{Clock, Component, Components, EVERY_WEEKDAY, Expression};
use crate::civil::{DAY, Date, HOUR, MINUTE, SECOND};
use crate::cron::{Refused, shorthand};
use crate::zone::{Zone, Zones};

const MOST_COMPONENTS: usize = 241;
const LONGEST_NUMBER: i64 = i32::MAX as i64;

fn once(value: i64) -> Vec<Component> {
    each(&[value])
}

fn each(values: &[i64]) -> Vec<Component> {
    let component = |start: &i64| Component {
        start: *start,
        stop: None,
        repeat: 0,
    };
    values.iter().map(component).collect()
}

/// Splits off the time zone at the end.
pub(super) fn split_clock<'a>(
    text: &'a str,
    machine: &Rc<Zone>,
    zones: &Zones,
) -> (&'a str, Clock) {
    let without = |name: &str| {
        let start = text.len().checked_sub(name.len() + 1)?;
        let end = text.get(start..)?.strip_prefix(' ')?;
        end.eq_ignore_ascii_case(name).then(|| &text[..start])
    };
    if let Some(rest) = without("UTC") {
        return (rest, Clock::Zone(Rc::new(Zone::utc())));
    }
    for summer in [false, true] {
        if let Some(rest) = machine.abbreviation(summer).and_then(without) {
            let zone = Rc::clone(machine);
            return (rest, Clock::Season { zone, summer });
        }
    }
    if let Some((rest, name)) = text.rsplit_once(' ')
        && let Ok(zone) = zones.find(name)
    {
        return (rest, Clock::Zone(zone));
    }
    (text, Clock::Zone(Rc::clone(machine)))
}

/// The short forms.
pub(super) fn named(text: &str) -> Option<Expression> {
    let mut expression = Expression {
        weekdays: EVERY_WEEKDAY,
        year: None,
        month: None,
        day: None,
        from_end: false,
        hour: Some(once(0)),
        minute: Some(once(0)),
        microsecond: Some(once(0)),
    };
    match text.to_ascii_lowercase().as_str() {
        "minutely" => {
            expression.hour = None;
            expression.minute = None;
        }
        "hourly" => expression.hour = None,
        "daily" => {}
        "weekly" => expression.weekdays = 1 << 1,
        "monthly" => expression.day = Some(once(1)),
        "yearly" | "annually" | "anually" => {
            expression.month = Some(once(1));
            expression.day = Some(once(1));
        }
        "quarterly" => {
            expression.month = Some(each(&[1, 4, 7, 10]));
            expression.day = Some(once(1));
        }
        "biannually" | "bi-annually" | "semiannually" | "semi-annually" => {
            expression.month = Some(each(&[1, 7]));
            expression.day = Some(once(1));
        }
        _ => return None,
    }
    Some(expression)
}

pub(super) fn parse(text: &str) -> Result<Expression, Refused> {
    let mut reader = Reader { rest: text };
    let parsed = reader.expression();
    parsed.ok_or_else(|| {
        let fields = text.split_whitespace().count();
        Refused(
            if shorthand(text).is_some() || (fields == 5 && !text.contains(':')) {
                "this is the notation of cron. systemd writes Mon *-*-1 02:30".to_owned()
            } else if text.contains("*/") {
                "a step needs a start, such as 0/15 instead of */15".to_owned()
            } else {
                "it is not a calendar expression such as Mon *-*-1 02:30".to_owned()
            },
        )
    })
}

struct Reader<'a> {
    rest: &'a str,
}

impl Reader<'_> {
    fn expression(&mut self) -> Option<Expression> {
        let weekdays = self.weekdays()?;
        let mut expression = Expression {
            weekdays: if weekdays == 0 {
                EVERY_WEEKDAY
            } else {
                weekdays
            },
            year: None,
            month: None,
            day: None,
            from_end: false,
            hour: Some(once(0)),
            minute: Some(once(0)),
            microsecond: Some(once(0)),
        };
        if let Some(seconds) = self.rest.strip_prefix('@') {
            return Some(Expression {
                weekdays: expression.weekdays,
                ..since_1970(seconds)?
            });
        }
        self.date(&mut expression)?;
        if !self.rest.is_empty() {
            self.time(&mut expression)?;
        }
        Some(expression)
    }

    fn eat(&mut self, text: &str) -> bool {
        match self.rest.strip_prefix(text) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    fn skip_spaces(&mut self) {
        self.rest = self.rest.trim_start_matches(' ');
    }

    /// Reads the days of the week. There may be none.
    fn weekdays(&mut self) -> Option<u8> {
        let mut found = 0;
        let mut range_from: Option<i64> = None;
        loop {
            let Some(day) = self.weekday()? else {
                return (found == 0).then_some(0);
            };
            match range_from.take() {
                Some(first) if first > day => return None,
                Some(first) => (first..=day).for_each(|day| found |= weekday_bit(day)),
                None => {
                    found |= weekday_bit(day);
                    if self.eat("..") || self.eat("-") {
                        range_from = Some(day);
                    }
                }
            }
            if range_from.is_none() && !self.eat(",") {
                let ends = self.rest.is_empty() || self.rest.starts_with(' ');
                self.skip_spaces();
                return ends.then_some(found);
            }
            if self.rest.is_empty() || self.rest.starts_with(' ') {
                self.skip_spaces();
                return range_from.is_none().then_some(found);
            }
        }
    }

    /// Reads the name of a day, which counts from Monday here. The outer
    /// nothing means that something else follows the name.
    #[expect(
        clippy::option_option,
        reason = "no name and a wrong name are two answers"
    )]
    fn weekday(&mut self) -> Option<Option<i64>> {
        const NAMES: [&str; 7] = [
            "monday",
            "tuesday",
            "wednesday",
            "thursday",
            "friday",
            "saturday",
            "sunday",
        ];
        for (day, name) in (0..).zip(NAMES) {
            for name in [name, &name[..3]] {
                let Some(start) = self.rest.get(..name.len()) else {
                    continue;
                };
                if start.eq_ignore_ascii_case(name) {
                    self.rest = &self.rest[name.len()..];
                    let ends = self.rest.is_empty() || self.rest.starts_with(['-', '.', ',', ' ']);
                    return ends.then_some(Some(day));
                }
            }
        }
        Some(None)
    }

    fn date(&mut self, expression: &mut Expression) -> Option<()> {
        let start = self.rest;
        if start.is_empty() {
            return Some(());
        }
        let first = self.components(false)?;
        if self.rest.is_empty() || self.rest.starts_with(':') {
            self.rest = start;
            return Some(());
        }
        let from_end = self.eat("~");
        if !from_end && !self.eat("-") {
            return None;
        }
        let second = self.components(false)?;
        if self.rest.is_empty() || self.rest.starts_with(' ') {
            expression.month = first;
            expression.day = second;
            expression.from_end = from_end;
        } else {
            if from_end {
                return None;
            }
            expression.from_end = self.eat("~");
            if !expression.from_end && !self.eat("-") {
                return None;
            }
            expression.year = first;
            expression.month = second;
            expression.day = self.components(false)?;
            if !self.rest.is_empty() && !self.rest.starts_with(' ') {
                return None;
            }
        }
        self.skip_spaces();
        Some(())
    }

    fn time(&mut self, expression: &mut Expression) -> Option<()> {
        expression.hour = self.components(false)?;
        if !self.eat(":") {
            return None;
        }
        expression.minute = self.components(false)?;
        if self.eat(":") {
            expression.microsecond = self.components(true)?;
        }
        self.rest.is_empty().then_some(())
    }

    /// Reads a list of components, or an asterisk.
    fn components(&mut self, seconds: bool) -> Option<Components> {
        if self.eat("*") {
            let every_second = Component {
                start: 0,
                stop: None,
                repeat: SECOND,
            };
            return Some(seconds.then(|| vec![every_second]));
        }
        let mut components = Vec::new();
        loop {
            components.push(self.component(seconds)?);
            if !self.eat(",") {
                break;
            }
        }
        (components.len() <= MOST_COMPONENTS).then_some(Some(components))
    }

    fn component(&mut self, seconds: bool) -> Option<Component> {
        let start = self.number(seconds)?;
        let mut stop = None;
        let mut repeat = 0;
        if self.eat("..") {
            stop = Some(self.number(seconds)?);
            repeat = if seconds { SECOND } else { 1 };
        }
        if self.eat("/") {
            repeat = self.number(seconds)?;
            if repeat == 0 {
                return None;
            }
        } else if seconds && stop.is_some_and(|stop| start + repeat > stop) {
            return None;
        }
        let ends = self.rest.is_empty() || self.rest.starts_with([' ', ',', '-', '~', ':']);
        ends.then_some(Component {
            start,
            stop,
            repeat,
        })
    }

    fn digits(&mut self) -> &str {
        let length = self.rest.bytes().take_while(u8::is_ascii_digit).count();
        let (digits, rest) = self.rest.split_at(length);
        self.rest = rest;
        digits
    }

    /// Reads a number, or seconds with a fraction as microseconds.
    fn number(&mut self, seconds: bool) -> Option<i64> {
        let mut value: i64 = self.digits().parse().ok()?;
        if seconds {
            value = value.checked_mul(SECOND)?;
            if self.rest.starts_with('.') && !self.rest.starts_with("..") {
                self.eat(".");
                value += fraction(self.digits())?;
            }
        }
        (value <= LONGEST_NUMBER).then_some(value)
    }
}

/// The digits after the point of a number of seconds, as microseconds.
fn fraction(digits: &str) -> Option<i64> {
    let first: String = digits.chars().chain("000000".chars()).take(6).collect();
    let rounded = digits.as_bytes().get(6).is_some_and(|digit| *digit >= b'5');
    let value: i64 = first.parse().ok()?;
    (!digits.is_empty()).then_some(value + i64::from(rounded))
}

/// The one second that a number of seconds since 1970 stands for.
fn since_1970(seconds: &str) -> Option<Expression> {
    let at = seconds.parse::<i64>().ok()?.checked_mul(SECOND)?;
    let digits = seconds.bytes().all(|byte| byte.is_ascii_digit());
    let date = Date::of(at);
    let time = at.rem_euclid(DAY);
    digits.then(|| Expression {
        weekdays: EVERY_WEEKDAY,
        year: Some(once(date.year)),
        month: Some(once(date.month)),
        day: Some(once(date.day)),
        from_end: false,
        hour: Some(once(time / HOUR)),
        minute: Some(once(time % HOUR / MINUTE)),
        microsecond: Some(once(time % MINUTE)),
    })
}

/// The bit of a day that counts from Monday.
fn weekday_bit(day: i64) -> u8 {
    1 << ((day + 1) % 7)
}
