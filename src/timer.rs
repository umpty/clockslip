//! Timer units of systemd, and the files that change them.

use std::path::Path;
use std::rc::Rc;

use crate::cron::Refused;
use crate::finding::Code;
use crate::found::{Defaults, Entry, Found, TEMPLATE, Text, is_template};
use crate::job::{Job, System, Timing};
use crate::systemd::{TimeSpan, time_span};
use crate::unit::{self, Statement};

/// The settings of the section, and what they hold.
const KNOWN: [(&str, Setting); 17] = [
    ("OnCalendar", Setting::Calendar),
    ("OnActiveSec", Setting::Relative("after its start", true)),
    ("OnBootSec", Setting::Relative("after boot", true)),
    (
        "OnStartupSec",
        Setting::Relative("after the start of systemd", true),
    ),
    (
        "OnUnitActiveSec",
        Setting::Relative("after the last start", false),
    ),
    (
        "OnUnitInactiveSec",
        Setting::Relative("after the last end", false),
    ),
    ("OnClockChange", Setting::Event("when the clock is set")),
    (
        "OnTimezoneChange",
        Setting::Event("when the time zone changes"),
    ),
    ("RandomizedDelaySec", Setting::Delay),
    ("RandomizedOffsetSec", Setting::Delay),
    ("AccuracySec", Setting::Span),
    ("Persistent", Setting::Switch),
    ("WakeSystem", Setting::Switch),
    ("RemainAfterElapse", Setting::Switch),
    ("FixedRandomDelay", Setting::Switch),
    ("DeferReactivation", Setting::Switch),
    ("Unit", Setting::Unit),
];

#[derive(Debug, Clone, Copy)]
enum Setting {
    Calendar,
    /// A time after something else, and whether that happens by itself.
    Relative(&'static str, bool),
    Event(&'static str),
    Delay,
    Span,
    Switch,
    Unit,
}

/// Where a setting stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Timer,
    /// Another section of a timer.
    Other,
    /// One that systemd passes over.
    Unknown,
}

const UNIT_TYPES: [&str; 11] = [
    "service",
    "socket",
    "target",
    "device",
    "mount",
    "automount",
    "swap",
    "timer",
    "path",
    "slice",
    "scope",
];
const LONGEST_UNIT: usize = 255;

pub fn read(name: &Rc<str>, content: &str, defaults: &Defaults, found: &mut Found) {
    // An empty file masks the unit.
    if content.is_empty() {
        return;
    }
    if is_template(content) {
        found.leave_out(name, TEMPLATE);
        return;
    }
    let mut own = found.alike();
    let mut reader = Reader {
        text: Text::new(name, content, &mut own.problems),
        defaults,
        unit: unit_name(name),
        is_whole: !name.ends_with(".conf"),
        section: 1,
        inside: Section::Other,
        waits: None,
        starts: false,
        events: [None; 2],
        delays: [0; 2],
        found: own,
    };
    for (line, statement) in unit::read(content) {
        reader.statement(line, statement);
    }
    reader.finish();
    found.append(reader.found);
}

struct Reader<'a> {
    text: Text<'a>,
    defaults: &'a Defaults,
    unit: String,
    /// Whether this is the timer itself and not a file that changes it.
    is_whole: bool,
    /// The line of the last `[Timer]`.
    section: usize,
    inside: Section,
    /// The first setting that waits for the unit to start or to end.
    waits: Option<usize>,
    /// Whether something starts the timer by itself.
    starts: bool,
    events: [Option<(usize, &'static str)>; 2],
    /// The random delay and offset, in seconds.
    delays: [u64; 2],
    found: Found,
}

impl Reader<'_> {
    fn statement(&mut self, line: usize, statement: Statement) {
        match statement {
            Statement::Section(name) => self.enter(line, &name),
            Statement::Setting(key, value) => match self.inside {
                Section::Timer => self.set(line, &key, &value),
                Section::Other if KNOWN.iter().any(|(name, _)| *name == key) => {
                    self.ignore(line, &format!("{key} belongs in [Timer]"));
                }
                Section::Other | Section::Unknown => {}
            },
            Statement::Ignored(_) if self.inside == Section::Unknown => {}
            Statement::Ignored(reason) => self.ignore(line, &reason),
            Statement::Broken(reason) => self.broken(line, reason),
        }
    }

    fn enter(&mut self, line: usize, name: &str) {
        self.inside = match name {
            "Timer" => Section::Timer,
            "Unit" | "Install" => Section::Other,
            _ => Section::Unknown,
        };
        if self.inside == Section::Timer {
            self.section = line;
        } else if self.inside == Section::Unknown && !name.starts_with("X-") {
            let hint = if name.eq_ignore_ascii_case("Timer") {
                ". It is [Timer]"
            } else {
                ""
            };
            self.ignore(
                line,
                &format!("there is no section [{name}] in a timer{hint}"),
            );
        }
    }

    fn ignore(&mut self, line: usize, reason: &str) {
        let message = format!("systemd ignores the line, because {reason}");
        self.found
            .note(&self.text, line, System::Systemd, Code::Ignored, message);
    }

    fn refuse(&mut self, line: usize, expression: &str, reason: String) {
        let refused = Refused(reason);
        self.found
            .refuse(&self.text, line, System::Systemd, expression, &refused);
    }

    /// systemd does not load a timer that it cannot read to the end. Of a file
    /// that changes one it uses what comes before.
    fn broken(&mut self, line: usize, reason: String) {
        self.refuse(line, "", reason);
        if self.is_whole {
            self.starts = true;
            for job in &mut self.found.jobs {
                job.idle = Some("systemd ignores the timer because of a mistake in it".to_owned());
            }
        }
    }

    fn set(&mut self, line: usize, key: &str, value: &str) {
        let known = KNOWN.iter().find(|(name, _)| *name == key);
        let Some((_, setting)) = known else {
            if !key.starts_with("X-") {
                self.ignore(line, &unknown(key));
            }
            return;
        };
        let expression = format!("{key}={value}");
        match *setting {
            // Setting any of these to nothing takes back all of them.
            Setting::Calendar | Setting::Relative(..) if value.is_empty() => {
                self.found.jobs.clear();
                self.starts = false;
                self.waits = None;
            }
            // What such a value becomes depends on the unit.
            Setting::Calendar | Setting::Relative(..) if value.contains('%') => {
                self.starts = true;
                self.add(
                    line,
                    expression,
                    "at a time that depends on the unit".to_owned(),
                );
            }
            Setting::Calendar => {
                let entry = Entry {
                    system: System::Systemd,
                    expression: value,
                    zone: &self.defaults.machine,
                    line,
                    name: Some(self.unit.clone()),
                };
                let job = self.found.add(&self.text, entry, &self.defaults.zones);
                self.starts |= job.is_some();
            }
            Setting::Relative(after, by_itself) => match time_span(value) {
                None => self.refuse(line, &expression, not_a_span(value)),
                Some(TimeSpan::Infinite) => {
                    self.starts = true;
                    let message = "it never runs: infinity does not end".to_owned();
                    self.found
                        .note(&self.text, line, System::Systemd, Code::Never, message);
                    self.add(line, expression, "never".to_owned());
                }
                Some(TimeSpan::Of(_)) => {
                    if by_itself {
                        self.starts = true;
                    } else {
                        self.waits.get_or_insert(line);
                    }
                    self.add(line, expression, format!("{value} {after}"));
                }
            },
            Setting::Event(when) => {
                let place = usize::from(key == "OnTimezoneChange");
                match switch(value) {
                    Some(on) => self.events[place] = on.then_some((line, when)),
                    None => self.refuse(line, &expression, not_a_switch(value)),
                }
            }
            Setting::Delay => match time_span(value) {
                Some(span) => {
                    let seconds = match span {
                        TimeSpan::Of(time) => time / 1_000_000,
                        TimeSpan::Infinite => 0,
                    };
                    self.delays[usize::from(key == "RandomizedOffsetSec")] = seconds;
                }
                None => self.refuse(line, &expression, not_a_span(value)),
            },
            Setting::Span if time_span(value).is_none() => {
                self.refuse(line, &expression, not_a_span(value));
            }
            Setting::Switch if switch(value).is_none() => {
                self.refuse(line, &expression, not_a_switch(value));
            }
            Setting::Unit => self.target(line, value),
            Setting::Span | Setting::Switch => {}
        }
    }

    fn target(&mut self, line: usize, value: &str) {
        let reason = if value.contains('%') {
            return;
        } else if !is_unit(value) {
            format!("{value:?} is not the name of a unit, such as backup.service")
        } else if value == self.unit {
            "a timer cannot start itself".to_owned()
        } else {
            return;
        };
        self.ignore(line, &reason);
    }

    fn add(&mut self, line: usize, expression: String, when: String) {
        self.found.jobs.push(Job {
            place: self.text.place(line),
            name: Some(self.unit.clone()),
            system: System::Systemd,
            expression,
            zone: Rc::clone(&self.defaults.machine),
            timing: Timing::Unforeseen(when),
            delay: 0,
            idle: None,
            allowed: self.text.allowed(line),
        });
    }

    fn finish(&mut self) {
        let is_refused = self.found.jobs.iter().any(|job| job.idle.is_some());
        for (line, when) in self.events.into_iter().flatten() {
            let expression = self.text.lines.get(line - 1).unwrap_or(&"").trim();
            self.add(line, expression.to_owned(), when.to_owned());
            self.starts = true;
        }
        let delay = self.delays[0].saturating_add(self.delays[1]);
        for job in &mut self.found.jobs {
            job.delay = delay;
        }
        if !self.is_whole || self.starts || is_refused {
            return;
        }
        let Some(line) = self.waits else {
            let reason = "nothing in it says when it runs".to_owned();
            self.refuse(self.section, "", reason);
            return;
        };
        let message = "it never runs by itself: it waits for its unit, which something else has \
                       to start first. OnBootSec or OnActiveSec would"
            .to_owned();
        self.found
            .note(&self.text, line, System::Systemd, Code::Never, message);
    }
}

fn not_a_span(value: &str) -> String {
    format!("{value:?} is not a time span, such as 1h 30min")
}

fn not_a_switch(value: &str) -> String {
    format!("{value:?} is neither yes nor no")
}

/// Reads a boolean.
fn switch(value: &str) -> Option<bool> {
    let is_one_of = |words: [&str; 6]| words.iter().any(|word| value.eq_ignore_ascii_case(word));
    if is_one_of(["1", "yes", "y", "true", "t", "on"]) {
        Some(true)
    } else {
        is_one_of(["0", "no", "n", "false", "f", "off"]).then_some(false)
    }
}

fn is_unit(name: &str) -> bool {
    let is_valid = |c: char| c.is_ascii_alphanumeric() || ":-_.\\@".contains(c);
    let split = name.rsplit_once('.');
    let ends = split.is_some_and(|(start, end)| !start.is_empty() && UNIT_TYPES.contains(&end));
    ends && name.len() <= LONGEST_UNIT && !name.starts_with('@') && name.chars().all(is_valid)
}

/// Says that a setting does not exist, and which one was meant.
fn unknown(key: &str) -> String {
    let near =
        |known: &&str| distance(&known.to_ascii_lowercase(), &key.to_ascii_lowercase()) <= FURTHEST;
    let near = KNOWN.iter().map(|(known, _)| *known).find(near);
    let hint = near.map_or(String::new(), |known| format!(". It is {known}"));
    format!("there is no setting {key} in [Timer]{hint}")
}

/// A name with more mistakes than this is another name.
const FURTHEST: usize = 2;

/// The letters to add, leave out or replace to get from one word to another.
fn distance(one: &str, other: &str) -> usize {
    let mut row: Vec<usize> = (0..=other.chars().count()).collect();
    for (above, wanted) in one.chars().enumerate() {
        let mut corner = row[0];
        row[0] = above + 1;
        for (column, letter) in other.chars().enumerate() {
            let replaced = corner + usize::from(letter != wanted);
            corner = row[column + 1];
            row[column + 1] = replaced.min(corner + 1).min(row[column] + 1);
        }
    }
    row.last().copied().unwrap_or_default()
}

/// The name of the unit that a file belongs to.
fn unit_name(file: &str) -> String {
    let path = Path::new(file);
    let folder = path.parent().and_then(Path::file_name);
    let unit = folder
        .and_then(|folder| folder.to_str()?.strip_suffix(".d"))
        .filter(|unit| {
            Path::new(unit)
                .extension()
                .is_some_and(|end| end == "timer")
        });
    let name = path.file_name().and_then(|name| name.to_str());
    unit.or(name).unwrap_or(file).to_owned()
}
