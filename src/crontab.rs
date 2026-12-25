//! Crontabs of users and of the system.

use std::rc::Rc;

use crate::cron::Refused;
use crate::finding::Code;
use crate::found::{Defaults, Entry, Found, Text};
use crate::job::{System, Timing};
use crate::zone::Zone;

/// The two kinds of crontabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The time is followed by the command.
    User,
    /// The time is followed by the name of a user.
    System,
}

/// cronie delays a job by a day at most.
const LONGEST_DELAY: u64 = 24 * 60;

pub fn read(name: &Rc<str>, content: &str, kind: Kind, defaults: &Defaults, found: &mut Found) {
    let mut own = Found::default();
    let mut reader = Reader {
        text: Text::new(name, content, &mut own.problems),
        kind,
        defaults,
        zone: None,
        delay: 0,
        found: own,
    };
    for (line, text) in (1..).zip(content.split_inclusive('\n')) {
        reader.line(line, text);
    }
    let mut read = reader.found;
    if defaults.cron == System::Debian && read.findings.iter().any(|finding| finding.code.stops()) {
        for job in &mut read.jobs {
            job.idle = Some("cron ignores the whole file because of a mistake in it".to_owned());
        }
    }
    found.jobs.append(&mut read.jobs);
    found.findings.append(&mut read.findings);
    found.problems.append(&mut read.problems);
}

struct Reader<'a> {
    text: Text<'a>,
    kind: Kind,
    defaults: &'a Defaults,
    /// The zone in `CRON_TZ`, as far as the file was read.
    zone: Option<Rc<Zone>>,
    /// The number in `RANDOM_DELAY`, in minutes.
    delay: u64,
    found: Found,
}

impl Reader<'_> {
    fn line(&mut self, number: usize, text: &str) {
        let content = text.trim_start_matches([' ', '\t']);
        if content.trim_end().is_empty() || content.starts_with('#') {
            return;
        }
        let system = self.defaults.cron;
        if !text.ends_with('\n') {
            let what = if system == System::Debian {
                "file"
            } else {
                "line"
            };
            let message = format!(
                "{} ignores the {what}, because its last line does not end with a line break",
                system.name()
            );
            self.found
                .note(&self.text, number, system, Code::Ignored, message);
        }
        let line = content.trim_end_matches(['\n', '\r']);
        match variable(line) {
            Some((name, value)) => self.set(number, name, value),
            None => self.entry(number, line),
        }
        if let Some(job) = self.found.jobs.last_mut()
            && job.place.line == number
            && !text.ends_with('\n')
        {
            job.idle = Some("cron ignores the line, because no line break follows".to_owned());
        }
    }

    fn set(&mut self, line: usize, name: &str, value: &str) {
        let cronie = self.defaults.cron == System::Cronie;
        match name {
            "CRON_TZ" | "TZ" if value.is_empty() && !cronie => {}
            "CRON_TZ" if cronie => self.zone = self.find_zone(line, value),
            "CRON_TZ" | "TZ" if value != self.defaults.machine.name() => {
                let message = if name == "TZ" {
                    format!(
                        "TZ={value} is the time zone of the commands. The schedules stay in that \
                         of the machine"
                    )
                } else {
                    "Debian's cron does not know CRON_TZ. The schedules stay in the time zone of \
                     the machine"
                        .to_owned()
                };
                let system = self.defaults.cron;
                self.found
                    .note(&self.text, line, system, Code::ZoneIgnored, message);
            }
            "RANDOM_DELAY" if cronie => {
                let minutes = value.trim().parse().ok();
                self.delay = minutes
                    .filter(|minutes| *minutes <= LONGEST_DELAY)
                    .unwrap_or(0);
            }
            _ => {}
        }
    }

    /// Finds a zone as the C library does, which takes UTC for a wrong name.
    fn find_zone(&mut self, line: usize, name: &str) -> Option<Rc<Zone>> {
        if name.is_empty() {
            return None;
        }
        let zones = &self.defaults.zones;
        let unknown = match zones.find(name) {
            Ok(zone) => return Some(zone),
            Err(unknown) => unknown,
        };
        if let Some(zone) = Zone::posix(name) {
            return Some(Rc::new(zone));
        }
        let message = format!("{}. cronie takes UTC for it", unknown.describe(name));
        self.found
            .note(&self.text, line, System::Cronie, Code::ZoneUnknown, message);
        Some(Rc::clone(&self.defaults.utc))
    }

    fn entry(&mut self, line: usize, content: &str) {
        let system = self.defaults.cron;
        let content = match content.strip_prefix('-') {
            Some(rest) if system == System::Cronie => rest,
            _ => content,
        };
        let fields = if content.starts_with('@') { 1 } else { 5 };
        let (expression, command) = split_fields(content, fields);
        let is_whole = match self.kind {
            Kind::User => !command.is_empty(),
            // Debian's cron starts an empty command when a space follows the user.
            Kind::System if system == System::Debian => command.contains([' ', '\t']),
            Kind::System => command.split_whitespace().count() > 1,
        };
        let mistake = if content.starts_with([' ', '\t']) {
            Some("a space follows the hyphen")
        } else if command.starts_with('*') {
            Some("the command starts with *. Cron has five fields, and none for seconds")
        } else if !is_whole {
            Some(if self.kind == Kind::System {
                "the user or the command is missing"
            } else {
                "the command is missing"
            })
        } else {
            None
        };
        let zone = self.zone.clone();
        let entry = Entry {
            system,
            expression,
            zone: zone.as_ref().unwrap_or(&self.defaults.machine),
            line,
            name: None,
        };
        let delay = self.delay * 60;
        let Some(job) = self.found.add(&self.text, entry, &self.defaults.zones) else {
            return;
        };
        job.delay = delay;
        if zone.is_some()
            && let Timing::Cron(cron) = &job.timing
        {
            job.timing = Timing::CronElsewhere(cron.clone(), Rc::clone(&self.defaults.machine));
        }
        if let Some(mistake) = mistake {
            self.found.jobs.pop();
            let mistake = Refused(mistake.to_owned());
            self.found
                .refuse(&self.text, line, system, expression, &mistake);
        }
    }
}

/// Splits a line after a number of fields.
fn split_fields(content: &str, fields: usize) -> (&str, &str) {
    let mut rest = content;
    for _ in 0..fields {
        rest = rest.trim_start_matches([' ', '\t']);
        rest = &rest[rest.find([' ', '\t']).unwrap_or(rest.len())..];
    }
    let expression = &content[..content.len() - rest.len()];
    (expression, rest.trim_start_matches([' ', '\t']))
}

/// Reads a line as the setting of a variable, if it is one.
fn variable(content: &str) -> Option<(&str, &str)> {
    let (name, rest) = match quoted(content) {
        Some((name, _)) if name.contains('=') => return None,
        Some(split) => split,
        None if content.starts_with(['"', '\'']) => return None,
        None => content.split_at(content.find(|c: char| c == '=' || c.is_ascii_whitespace())?),
    };
    let value = rest.trim_start().strip_prefix('=')?.trim();
    match quoted(value) {
        Some((value, rest)) => rest.trim().is_empty().then_some((name, value)),
        None if value.starts_with(['"', '\'']) => None,
        None => Some((name, value)),
    }
}

/// Splits text that starts with a quote after the closing one.
fn quoted(text: &str) -> Option<(&str, &str)> {
    let quote = text.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    text[1..].split_once(quote)
}

/// Whether cron reads a file with this name in `cron.d`.
pub fn reads_name(system: System, name: &str) -> bool {
    if system == System::Debian {
        let plain = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_');
        return !name.is_empty() && name.bytes().all(plain);
    }
    let ends = ["~", ".rpmsave", ".rpmorig", ".rpmnew"];
    !name.starts_with(['.', '#']) && !ends.iter().any(|end| name.ends_with(end))
}
