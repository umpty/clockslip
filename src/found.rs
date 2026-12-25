//! What the readers of the file formats share.

use std::collections::BTreeMap;
use std::fmt::Display;
use std::rc::Rc;

use clap::ValueEnum;

use crate::cron::Refused;
use crate::finding::{Code, Finding};
use crate::job::{self, Job, Place, System};
use crate::yaml::Node;
use crate::zone::{Zone, Zones};

/// What holds for schedules that do not say it themselves.
pub struct Defaults {
    pub zones: Zones,
    /// The zone of the machine that runs the crontabs and timers.
    pub machine: Rc<Zone>,
    /// The zone of the controller manager of Kubernetes.
    pub controller: Rc<Zone>,
    pub utc: Rc<Zone>,
    /// The cron that reads the crontabs.
    pub cron: System,
}

/// What was found in the files.
#[derive(Debug, Default)]
pub struct Found {
    pub jobs: Vec<Job>,
    pub findings: Vec<Finding>,
    /// What could not be read.
    pub problems: Vec<String>,
    /// What was come across in a directory and left out on purpose.
    pub skipped: Vec<String>,
    /// Whether the file was named. Leaving it out is a problem then.
    pub named: bool,
}

/// Whether text is filled in by a program such as Helm before the system sees
/// it. GitHub's own `${{` is not meant.
pub fn is_template(text: &str) -> bool {
    text.contains("{%") || text.replace("${{", "").contains("{{")
}

pub const TEMPLATE: &str = "it is a template. Check what it renders to";

/// A file with its lines, for places and for the comments that permit
/// something.
pub struct Text<'a> {
    pub name: &'a Rc<str>,
    pub lines: Vec<&'a str>,
    /// The codes in `clockslip: allow` comments, by line.
    permits: BTreeMap<usize, Vec<Code>>,
}

impl<'a> Text<'a> {
    pub fn new(name: &'a Rc<str>, content: &'a str, problems: &mut Vec<String>) -> Self {
        let lines: Vec<&str> = content.lines().collect();
        let mut permits: BTreeMap<usize, Vec<Code>> = BTreeMap::new();
        for (line, text) in (1..).zip(&lines) {
            let Some((_, names)) = text.split_once("# clockslip: allow ") else {
                continue;
            };
            for code in names.split([',', ' ']).filter(|code| !code.is_empty()) {
                match Code::from_str(code, false) {
                    Ok(code) => permits.entry(line).or_default().push(code),
                    Err(_) => problems.push(format!(
                        "{name}:{line}: {code:?} is not a finding that can be allowed"
                    )),
                }
            }
        }
        Self {
            name,
            lines,
            permits,
        }
    }

    /// Whether another program puts the value there. Without quotes the braces
    /// of a template are a map to YAML.
    pub fn is_filled_in(&self, node: &Node) -> bool {
        if let Some(value) = node.text() {
            return is_template(value);
        }
        let is_map = |entry: &(Rc<Node>, Rc<Node>)| entry.0.text().is_none();
        let line = self.lines.get(node.line - 1).unwrap_or(&"");
        node.entries().iter().any(is_map) && is_template(line)
    }

    pub fn place(&self, line: usize) -> Place {
        Place {
            file: Some(Rc::clone(self.name)),
            line,
        }
    }

    /// The codes that comments on a line and right above it permit.
    pub fn allowed(&self, line: usize) -> Vec<Code> {
        if self.permits.is_empty() {
            return Vec::new();
        }
        let is_comment = |above: &usize| {
            let text = above.checked_sub(1).and_then(|line| self.lines.get(line));
            text.is_some_and(|text| text.trim_start().starts_with('#'))
        };
        let above = (0..line).rev().take_while(is_comment);
        let lines = std::iter::once(line).chain(above);
        let codes = lines.filter_map(|line| self.permits.get(&line));
        codes.flatten().copied().collect()
    }
}

/// A schedule in a file, before it is understood.
pub struct Entry<'a> {
    pub system: System,
    pub expression: &'a str,
    pub zone: &'a Rc<Zone>,
    pub line: usize,
    pub name: Option<String>,
}

/// More schedules than this are a mistake or an attack.
const MOST_JOBS: usize = 100_000;

impl Found {
    /// Nothing yet, from the same place.
    #[must_use]
    pub fn alike(&self) -> Self {
        Self {
            named: self.named,
            ..Self::default()
        }
    }

    /// Notes that something was not read.
    pub fn leave_out(&mut self, place: &impl Display, reason: &str) {
        let list = if self.named {
            &mut self.problems
        } else {
            &mut self.skipped
        };
        list.push(format!("{place}: left out, because {reason}"));
    }

    /// Adds what was found in another file.
    pub fn append(&mut self, mut other: Self) {
        let free = MOST_JOBS.saturating_sub(self.jobs.len());
        if other.jobs.len() > free {
            other.jobs.truncate(free);
            other
                .problems
                .push(format!("there are more than {MOST_JOBS} schedules"));
        }
        self.jobs.append(&mut other.jobs);
        self.findings.append(&mut other.findings);
        self.problems.append(&mut other.problems);
        self.skipped.append(&mut other.skipped);
    }

    /// Adds a job, or the finding that its schedule is refused.
    pub fn add(&mut self, text: &Text, entry: Entry, zones: &Zones) -> Option<&mut Job> {
        if self.jobs.len() >= MOST_JOBS {
            let problem = format!("{}: there are more than {MOST_JOBS} schedules", text.name);
            if self.problems.last() != Some(&problem) {
                self.problems.push(problem);
            }
            return None;
        }
        let read = job::read(entry.system, entry.expression, entry.zone, zones);
        let (timing, zone) = match read {
            Ok(read) => read,
            Err(refused) => {
                self.refuse(text, entry.line, entry.system, entry.expression, &refused);
                return None;
            }
        };
        let allowed = text.allowed(entry.line);
        self.jobs.push(Job {
            place: text.place(entry.line),
            name: entry.name,
            system: entry.system,
            expression: entry.expression.to_owned(),
            zone,
            timing,
            delay: 0,
            idle: None,
            allowed,
        });
        self.jobs.last_mut()
    }

    /// Adds the finding that a system refuses a schedule.
    pub fn refuse(&mut self, text: &Text, line: usize, system: System, entry: &str, why: &Refused) {
        let message = format!("{} refuses it: {why}", system.name());
        let finding = Finding::new(text.place(line), system, Code::Invalid, message);
        self.report(
            text,
            Finding {
                expression: Some(entry.to_owned()),
                ..finding
            },
        );
    }

    pub fn note(&mut self, text: &Text, line: usize, system: System, code: Code, message: String) {
        self.report(text, Finding::new(text.place(line), system, code, message));
    }

    fn report(&mut self, text: &Text, finding: Finding) {
        if !text.allowed(finding.place.line).contains(&finding.code) {
            self.findings.push(finding);
        }
    }
}
