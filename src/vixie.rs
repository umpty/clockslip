//! Cron on Linux: Debian's version of Vixie cron, and cronie of Fedora, Red
//! Hat, SUSE and Arch.

use std::rc::Rc;

use crate::civil::HOUR;
use crate::cron::{Cron, Field, Range, Refused, Unit, shorthand};
use crate::engine::{Habit, LeftOut, Repeated, Runs};
use crate::zone::Zone;

/// The version of cron that reads a crontab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavour {
    Debian,
    Cronie,
}

/// Cron takes a larger jump of the clock for a correction.
pub const LARGEST_JUMP: i64 = 3 * HOUR;

/// Reads a time specification without the command.
pub fn read(flavour: Flavour, text: &str) -> Result<Cron, Refused> {
    if text.starts_with('@') {
        let fields = shorthand(text).ok_or_else(|| {
            Refused(format!(
                "{text} is not one of @reboot, @yearly, @annually, @monthly, @weekly, @daily, \
                 @midnight and @hourly"
            ))
        })?;
        return Cron::read(fields, |unit, text| field(flavour, unit, text));
    }
    let fields: Vec<&str> = text
        .split([' ', '\t'])
        .filter(|field| !field.is_empty())
        .collect();
    let fields = <[&str; 5]>::try_from(fields).map_err(|fields| {
        let seconds = if fields.len() > 5 {
            ". Cron knows no seconds and no years"
        } else {
            ""
        };
        Refused(format!(
            "it has {} instead of five fields{seconds}",
            fields.len()
        ))
    })?;
    Cron::read(fields, |unit, text| field(flavour, unit, text))
}

/// Reads one field.
pub fn field(flavour: Flavour, unit: Unit, text: &str) -> Result<Field, Refused> {
    let mut reader = Reader {
        flavour,
        unit,
        text,
        rest: text,
    };
    reader.list()
}

struct Reader<'a> {
    flavour: Flavour,
    unit: Unit,
    text: &'a str,
    rest: &'a str,
}

impl<'a> Reader<'a> {
    fn list(&mut self) -> Result<Field, Refused> {
        let mut ranges = Vec::new();
        let mut random = false;
        loop {
            let (range, picked) = self.range()?;
            ranges.push(range);
            random |= picked;
            if !self.eat(',') {
                break;
            }
        }
        if self.flavour == Flavour::Cronie && !self.rest.is_empty() {
            return Err(self.wrong(&format!("cannot go on with {}", self.rest)));
        }
        let mut field = Field::new(ranges, self.text.starts_with('*'));
        field.random = random;
        field.ignored = (!self.rest.is_empty()).then(|| self.rest.to_owned());
        if self.unit == Unit::DayOfWeek {
            let sunday = field.bits | field.bits >> 7 & 1;
            field.bits = sunday & Unit::DayOfWeek.all();
        }
        Ok(field)
    }

    /// The highest value. Sunday is 0 and 7.
    fn highest(&self) -> u32 {
        self.unit.highest() + u32::from(self.unit == Unit::DayOfWeek)
    }

    /// Reads a range, and tells whether cron picks one value of it.
    fn range(&mut self) -> Result<(Range, bool), Refused> {
        let (lowest, highest) = (self.unit.lowest(), self.highest());
        let cronie = self.flavour == Flavour::Cronie;
        if self.eat('*') {
            let step = self.step()?;
            let range = Range {
                low: lowest,
                high: highest,
                step,
            };
            return Ok((range, false));
        }
        if cronie && self.eat('~') {
            return self.random(lowest);
        }
        let low = self.value()?;
        if cronie && self.eat('~') {
            return self.random(low);
        }
        if !self.eat('-') {
            if self.rest.starts_with('/') {
                return Err(self.wrong(&format!(
                    "a step needs a range, such as {low}-{highest}{}",
                    self.rest
                )));
            }
            self.check(low)?;
            let range = Range {
                low,
                high: low,
                step: 1,
            };
            return Ok((range, false));
        }
        let high = self.value()?;
        if cronie && high == 0 && low > 0 && self.unit == Unit::DayOfWeek {
            // Version 1.8 reads it as 7. The versions before it refuse the range
            // or, worse, match nothing.
            return Err(self.wrong(&format!(
                "only cronie 1.8 knows a range that ends on day 0. Write {low}-7"
            )));
        }
        if cronie && low > high {
            return Err(self.wrong(&format!("the range from {low} to {high} is backwards")));
        }
        let step = self.step()?;
        self.check(low)?;
        self.check(high)?;
        Ok((Range { low, high, step }, false))
    }

    /// Reads what follows a tilde.
    fn random(&mut self, low: u32) -> Result<(Range, bool), Refused> {
        let high = if self.rest.is_empty() || self.rest.starts_with(',') {
            self.highest()
        } else {
            self.value()?
        };
        self.check(low)?;
        self.check(high)?;
        if low > high {
            return Err(self.wrong(&format!("the range from {low} to {high} is backwards")));
        }
        Ok((Range { low, high, step: 1 }, true))
    }

    fn step(&mut self) -> Result<u32, Refused> {
        if !self.eat('/') {
            return Ok(1);
        }
        let word = self.word();
        match word.parse() {
            Ok(step) if step > 0 && i32::try_from(step).is_ok() => Ok(step),
            _ => Err(self.wrong(&format!("the step has to be a number from 1, not {word:?}"))),
        }
    }

    fn value(&mut self) -> Result<u32, Refused> {
        let word = self.word();
        if let Some(value) = self.unit.named(word) {
            return Ok(value);
        }
        match word.parse() {
            Ok(value) if i32::try_from(value).is_ok() => Ok(value),
            _ if word.is_empty() && self.rest.is_empty() => Err(self.wrong("a value is missing")),
            _ if word.is_empty() => Err(self.wrong(&format!("cannot read {}", self.rest))),
            _ => Err(self.wrong(&format!("{word} is not a value"))),
        }
    }

    fn check(&self, value: u32) -> Result<(), Refused> {
        let (lowest, highest) = (self.unit.lowest(), self.highest());
        if (lowest..=highest).contains(&value) {
            return Ok(());
        }
        Err(self.wrong(&format!("{value} is not from {lowest} to {highest}")))
    }

    fn word(&mut self) -> &'a str {
        let length = self
            .rest
            .bytes()
            .take_while(u8::is_ascii_alphanumeric)
            .count();
        let (word, rest) = self.rest.split_at(length);
        self.rest = rest;
        // Longer text is not a number or a name to cron.
        let longest = match self.flavour {
            Flavour::Debian => 999,
            Flavour::Cronie => 131_071,
        };
        if length > longest { "" } else { word }
    }

    fn eat(&mut self, character: char) -> bool {
        match self.rest.strip_prefix(character) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    fn wrong(&self, reason: &str) -> Refused {
        Refused(format!("{} {}: {reason}", self.unit.name(), self.text))
    }
}

/// How cron treats a job when the clock of the machine jumps. Jobs that run
/// all the time follow the clock. The others are made up for and never
/// repeated.
pub fn habit(cron: &Cron) -> Habit {
    Habit {
        left_out: if cron.wild {
            LeftOut::Lost
        } else {
            LeftOut::Late
        },
        repeated: if cron.wild {
            Repeated::Again
        } else {
            Repeated::Once
        },
        limit: LARGEST_JUMP,
    }
}

/// The runs in the time zone of the machine.
pub fn runs(cron: Cron, machine: Rc<Zone>, after: i64) -> Runs<Cron> {
    let habit = habit(&cron);
    Runs::new(cron, machine, habit, after)
}

/// The runs of a job with `CRON_TZ` in cronie, which follow the clock of
/// `zone` through each jump. While the clock of the machine itself repeats an
/// hour, cronie holds back every job at a fixed time, these included.
pub fn runs_elsewhere(cron: Cron, zone: Rc<Zone>, machine: &Zone, after: i64) -> Runs<Cron> {
    let pauses = if cron.wild {
        Vec::new()
    } else {
        repeated_hours(machine)
    };
    let habit = Habit {
        left_out: LeftOut::Lost,
        repeated: Repeated::Again,
        limit: LARGEST_JUMP,
    };
    Runs::new(cron, zone, habit, after).with_pauses(pauses)
}

/// The instants between which the clock of a zone shows the times that it has
/// shown before.
fn repeated_hours(zone: &Zone) -> Vec<(i64, i64)> {
    zone.spans()
        .windows(2)
        .map(|pair| (pair[1].start, pair[0].offset - pair[1].offset))
        .filter(|&(_, back)| back > 0 && back <= LARGEST_JUMP)
        .map(|(start, back)| (start, start + back))
        .collect()
}
