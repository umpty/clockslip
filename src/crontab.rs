//! Crontabs of users and of the system.

use std::rc::Rc;

use crate::cron::Refused;
use crate::finding::Code;
use crate::found::{Defaults, Entry, Found, TEMPLATE, Text, is_template};
use crate::job::{System, Timing};
use crate::user;
use crate::zone::Zone;

/// The two kinds of crontabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The time is followed by the command.
    User,
    /// The time is followed by the name of a user.
    System,
}

impl Kind {
    /// The fields between the time and the command.
    fn users(self) -> usize {
        usize::from(self == Self::System)
    }
}

/// cronie delays a job by a day at most.
const LONGEST_DELAY: u64 = 24 * 60;

/// How much of a crontab a program reads.
struct Limits {
    /// Bytes of a line in which a variable is looked for.
    setting: usize,
    /// Bytes of a command from which it is refused.
    command: usize,
    /// The first line on which nothing may stand any more.
    line: usize,
    /// Bytes of comments and blank lines in one go.
    comments: usize,
    settings: usize,
    entries: usize,
}

const NONE: usize = usize::MAX;
const DEBIAN: Limits = Limits {
    setting: 998,
    command: 999,
    line: 10_004,
    comments: NONE,
    settings: NONE,
    entries: NONE,
};
const CRONIE_USER: Limits = Limits {
    setting: 131_071,
    command: NONE,
    line: NONE,
    comments: 32_768,
    settings: 1000,
    entries: 10_000,
};
const CRONIE_SYSTEM: Limits = Limits {
    comments: NONE,
    settings: NONE,
    entries: NONE,
    ..CRONIE_USER
};

pub fn read(name: &Rc<str>, content: &str, kind: Kind, defaults: &Defaults, found: &mut Found) {
    let mut own = found.alike();
    let mut reader = Reader {
        text: Text::new(name, content, &mut own.problems),
        kind,
        defaults,
        limits: match (defaults.cron, kind) {
            (System::Debian, _) => &DEBIAN,
            (_, Kind::User) => &CRONIE_USER,
            (_, Kind::System) => &CRONIE_SYSTEM,
        },
        zone: None,
        delay: 0,
        settings: 0,
        entries: 0,
        dropped: None,
        found: own,
    };
    reader.file(content);
    let mut read = reader.found;
    if let Some(reason) = reader.dropped {
        for job in &mut read.jobs {
            job.idle = Some(reason.to_owned());
        }
    }
    found.append(read);
}

struct Reader<'a> {
    text: Text<'a>,
    kind: Kind,
    defaults: &'a Defaults,
    limits: &'static Limits,
    /// The zone in `CRON_TZ`, as far as the file was read.
    zone: Option<Rc<Zone>>,
    /// The number in `RANDOM_DELAY`, in minutes.
    delay: u64,
    settings: usize,
    entries: usize,
    /// Why cron ignores the whole file.
    dropped: Option<&'static str>,
    found: Found,
}

const TOO_LONG: &str = "cron ignores the whole file because it is too long";
const MISTAKE: &str = "cron ignores the whole file because of a mistake in it";

impl<'a> Reader<'a> {
    /// Walks through the text in the steps of cron. Only spaces, tabs and line
    /// breaks are blank, and a zero byte ends a line without counting as one.
    fn file(&mut self, content: &'a str) {
        let mut rest = content;
        let mut line = 1;
        let mut passed = 0;
        while !rest.is_empty() {
            let start = rest.trim_start_matches([' ', '\t']);
            if start.starts_with(['\n', '#']) {
                let length = rest.find('\n').map_or(rest.len(), |end| end + 1);
                passed += length;
                rest = &rest[length..];
                line += 1;
            } else if start.is_empty() {
                break;
            } else {
                passed += rest.len() - start.len() + 1;
            }
            if passed > self.limits.comments {
                let limit = self.limits.comments;
                self.drop_file(
                    line,
                    &format!("a comment is longer than {limit} characters"),
                );
                passed = 0;
            }
            if start.starts_with(['\n', '#']) {
                continue;
            }
            passed = 0;
            let end = start.find(['\n', '\0']);
            self.line(line, &start[..end.unwrap_or(start.len())], end.is_some());
            let after = end.map_or("", |end| &start[end..]);
            line += usize::from(after.starts_with('\n'));
            rest = after.get(1..).unwrap_or_default();
        }
    }

    fn line(&mut self, number: usize, line: &'a str, is_ended: bool) {
        let system = self.defaults.cron;
        if !is_ended {
            let what = if system == System::Debian {
                self.dropped.get_or_insert(MISTAKE);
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
        let start = &line[..line.floor_char_boundary(self.limits.setting)];
        if let Some((name, value)) = variable(start) {
            self.settings += 1;
            self.set(number, name, value);
        } else {
            self.entries += 1;
            self.entry(number, line);
        }
        if number >= self.limits.line && self.dropped != Some(TOO_LONG) {
            self.drop_file(number, "it has more than 10000 lines");
        } else if self.settings == self.limits.settings.saturating_add(1) {
            self.drop_file(number, "it sets more than 1000 variables");
        } else if self.entries == self.limits.entries.saturating_add(1) {
            self.drop_file(number, "it has more than 10000 jobs");
        }
        if !is_ended
            && let Some(job) = self.found.jobs.last_mut()
            && job.place.line == number
        {
            job.idle = Some("cron ignores the line, because no line break follows".to_owned());
        }
    }

    /// Reports why cron ignores the whole file.
    fn drop_file(&mut self, line: usize, reason: &str) {
        self.dropped = Some(TOO_LONG);
        let system = self.defaults.cron;
        let message = format!("{} ignores the whole file, because {reason}", system.name());
        self.found
            .note(&self.text, line, system, Code::Ignored, message);
    }

    fn refuse(&mut self, line: usize, expression: &str, mistake: &str) {
        if self.defaults.cron == System::Debian {
            self.dropped.get_or_insert(MISTAKE);
        }
        let mistake = Refused(mistake.to_owned());
        self.found
            .refuse(&self.text, line, self.defaults.cron, expression, &mistake);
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
                let minutes = whole_number(value).filter(|minutes| *minutes <= LONGEST_DELAY);
                self.delay = minutes.unwrap_or(0);
                if minutes.is_none() {
                    let message = format!(
                        "cronie ignores RANDOM_DELAY={value}. It takes 0 to {LONGEST_DELAY} minutes"
                    );
                    self.found
                        .note(&self.text, line, System::Cronie, Code::Ignored, message);
                }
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
        let hyphen = content
            .strip_prefix('-')
            .filter(|_| system == System::Cronie);
        let content = hyphen.unwrap_or(content);
        let fields = if content.starts_with('@') { 1 } else { 5 };
        let (expression, command) = split_fields(content, fields);
        let (before_command, _) = split_fields(content, fields + self.kind.users());
        if is_template(before_command) {
            self.found.leave_out(&self.text.place(line), TEMPLATE);
            return;
        }
        let zone = self.zone.clone();
        let entry = Entry {
            system,
            expression,
            zone: zone.as_ref().unwrap_or(&self.defaults.machine),
            line,
            name: None,
        };
        let delay = self.delay * 60;
        let before = self.found.jobs.len();
        let Some(job) = self.found.add(&self.text, entry, &self.defaults.zones) else {
            if system == System::Debian {
                self.dropped.get_or_insert(MISTAKE);
            }
            return;
        };
        job.delay = delay;
        if zone.is_some()
            && let Timing::Cron(cron) = &job.timing
        {
            job.timing = Timing::CronElsewhere(cron.clone(), Rc::clone(&self.defaults.machine));
        }
        let mistake = if hyphen.is_some_and(|rest| rest.starts_with([' ', '\t'])) {
            Some("a space follows the hyphen".to_owned())
        } else if hyphen.is_some() && self.kind == Kind::User && !self.is_of_root() {
            Some("only a crontab of root or the system can have a hyphen there".to_owned())
        } else {
            self.mistake_in(line, command)
        };
        if let Some(mistake) = mistake {
            self.found.jobs.truncate(before);
            self.refuse(line, expression, &mistake);
            return;
        }
        let (_, command) = split_user(self.kind, command);
        let first = command.split_whitespace().next();
        let message = match first {
            None => format!("{} runs an empty command", system.name()),
            Some(first) if user::is_time(first) => format!(
                "{first} stands where the command belongs. Cron has five fields, and none for \
                 seconds"
            ),
            _ => return,
        };
        self.found
            .note(&self.text, line, system, Code::NoCommand, message);
    }

    /// Whether the file is the crontab of root, by its name.
    fn is_of_root(&self) -> bool {
        let name = self.text.name.rsplit(['/', '\\']).next();
        name == Some("root")
    }

    /// What is wrong with the text after the time.
    fn mistake_in(&self, line: usize, text: &str) -> Option<String> {
        let debian = self.defaults.cron == System::Debian;
        if text.starts_with('*') {
            return Some(
                "the command starts with *. Cron has five fields, and none for seconds".to_owned(),
            );
        }
        let (user, command) = split_user(self.kind, text);
        if self.kind == Kind::System {
            // Debian's cron starts an empty command when a space follows the user.
            let has_command = if debian {
                text.len() > user.len()
            } else {
                !command.trim_start_matches([' ', '\t']).is_empty()
            };
            if user.is_empty() || !has_command {
                return Some("the user or the command is missing".to_owned());
            }
            if let Some(mistake) = user::mistake(user) {
                return Some(mistake);
            }
            // A user can be called that, and then the comment says so.
            if user::is_command(user) && !self.text.allowed(line).contains(&Code::Invalid) {
                return Some(format!(
                    "{user} is a command, and the name of a user belongs there"
                ));
            }
        } else if text.is_empty() && !debian {
            return Some("the command is missing".to_owned());
        }
        let limit = self.limits.command;
        (length(command) >= limit)
            .then(|| format!("the command is longer than {} characters", limit - 1))
    }
}

/// Splits the text after the time into the user and the command.
fn split_user(kind: Kind, text: &str) -> (&str, &str) {
    match kind {
        Kind::User => ("", text),
        Kind::System => text.split_once([' ', '\t']).unwrap_or((text, "")),
    }
}

/// Reads the number that text starts with, and 0 when there is none, like C.
fn whole_number(text: &str) -> Option<u64> {
    let text = text.trim_start_matches(is_space);
    let unsigned = text.strip_prefix('+').unwrap_or(text);
    let end = unsigned.find(|c: char| !c.is_ascii_digit());
    match &unsigned[..end.unwrap_or(unsigned.len())] {
        "" if text.starts_with('-') && text[1..].starts_with(|c: char| c.is_ascii_digit()) => None,
        "" => Some(0),
        digits => digits.parse().ok(),
    }
}

/// The length in bytes. A byte that is not UTF-8 was replaced by a character of
/// three.
fn length(text: &str) -> usize {
    text.len() - 2 * text.matches(char::REPLACEMENT_CHARACTER).count()
}

/// The characters that C takes for white space.
fn is_space(character: char) -> bool {
    matches!(character, ' ' | '\t'..='\r')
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
        None => content.split_at(content.find(|c| c == '=' || is_space(c))?),
    };
    let value = rest.trim_start_matches(is_space).strip_prefix('=')?;
    let value = value.trim_matches(is_space);
    match quoted(value) {
        Some((value, rest)) => {
            let ends = rest.trim_matches(is_space).is_empty();
            ends.then_some((name, value))
        }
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
