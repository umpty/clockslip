//! The schedules of GitHub Actions.
//!
//! What GitHub runs is not public. This follows its documentation and the
//! checks in the language server that it publishes.

use std::rc::Rc;

use crate::cron::{Cron, Field, Range, Refused, Unit};
use crate::engine::{Calendar, Habit, LeftOut, Repeated, Runs};
use crate::vixie::LARGEST_JUMP;
use crate::zone::Zone;

pub fn read(text: &str) -> Result<Cron, Refused> {
    if text.starts_with('@') {
        return Err(Refused(
            "GitHub does not know the short forms that start with @".to_owned(),
        ));
    }
    if text.starts_with(' ') || text.ends_with(' ') {
        return Err(Refused("a space stands before or after it".to_owned()));
    }
    let fields: Vec<&str> = text.split(' ').filter(|field| !field.is_empty()).collect();
    let fields = <[&str; 5]>::try_from(fields)
        .map_err(|fields| Refused(format!("it has {} instead of five fields", fields.len())))?;
    Cron::read(fields, field)
}

/// Reads one field.
pub fn field(unit: Unit, text: &str) -> Result<Field, Refused> {
    let wrong = |reason: String| Refused(format!("{} {text}: {reason}", unit.name()));
    let ranges = text.split(',').map(|part| range(unit, part).map_err(wrong));
    let open = text.split(',').any(|part| matches!(part, "*" | "*/1"));
    Ok(Field::new(ranges.collect::<Result<_, _>>()?, open))
}

fn range(unit: Unit, part: &str) -> Result<Range, String> {
    let (values, step) = match part.split_once('/') {
        Some((values, step)) => (values, Some(number(unit, step)?)),
        None => (part, None),
    };
    if step == Some(0) {
        return Err("the step has to be a number from 1".to_owned());
    }
    let (low, high) = match values.split_once('-') {
        _ if values == "*" => (unit.lowest(), unit.highest()),
        Some((low, high)) => (value(unit, low)?, value(unit, high)?),
        None => {
            let low = value(unit, values)?;
            (low, if step.is_some() { unit.highest() } else { low })
        }
    };
    if low > high {
        return Err(format!("the range from {low} to {high} is backwards"));
    }
    Ok(Range {
        low,
        high,
        step: step.unwrap_or(1),
    })
}

fn value(unit: Unit, text: &str) -> Result<u32, String> {
    unit.named(text).map_or_else(|| number(unit, text), Ok)
}

fn number(unit: Unit, text: &str) -> Result<u32, String> {
    let (lowest, highest) = (unit.lowest(), unit.highest());
    // The language server also takes other notations of a number, such as `1.`.
    let is_digit = |byte: u8| byte.is_ascii_digit() || matches!(byte, b'.' | b'e' | b'E' | b'+');
    let value: Option<f64> = text.parse().ok().filter(|_| text.bytes().all(is_digit));
    let value = value.and_then(whole);
    let value = value.ok_or_else(|| format!("{text:?} is not a value"))?;
    if (lowest..=highest).contains(&value) {
        return Ok(value);
    }
    let sunday = if unit == Unit::DayOfWeek && value == 7 {
        ". Sunday is 0"
    } else {
        ""
    };
    Err(format!("{value} is not from {lowest} to {highest}{sunday}"))
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "it is whole, small and not negative"
)]
fn whole(value: f64) -> Option<u32> {
    let is_whole = value.fract() == 0.0 && (0.0..1000.0).contains(&value);
    is_whole.then_some(value as u32)
}

/// The runs. The documentation says that a run in the hour that is left out
/// comes after it. It does not say what happens in the hour that comes twice,
/// so there a job that does not run every hour is shown once.
pub fn runs(cron: Cron, zone: Rc<Zone>, after: i64) -> Runs<Cron> {
    let habit = habit(&cron);
    Runs::new(cron, zone, habit, after)
}

pub fn habit(cron: &Cron) -> Habit {
    let every_hour = cron.every_hour();
    Habit {
        left_out: if every_hour {
            LeftOut::Lost
        } else {
            LeftOut::LateOnce
        },
        repeated: if every_hour {
            Repeated::Again
        } else {
            Repeated::Once
        },
        limit: LARGEST_JUMP,
    }
}
