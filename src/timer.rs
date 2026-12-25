//! Timer units of systemd, and the files that change them.

use std::path::Path;
use std::rc::Rc;

use crate::found::{Defaults, Entry, Found, Text};
use crate::job::{Job, System, Timing};
use crate::systemd::time_span;

pub fn read(name: &Rc<str>, content: &str, defaults: &Defaults, found: &mut Found) {
    let text = Text::new(name, content, &mut found.problems);
    let unit = unit_name(name);
    let mut section = "";
    let mut calendars: Vec<(usize, String)> = Vec::new();
    let mut relative: Vec<(usize, String)> = Vec::new();
    let mut delay = 0;
    for (line, content) in statements(&text.lines) {
        if content.starts_with('[') {
            section = if content == "[Timer]" { "Timer" } else { "" };
            continue;
        }
        let Some((key, value)) = content.split_once('=').filter(|_| section == "Timer") else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        match key {
            // Setting any of these to nothing takes back all of them.
            "OnCalendar" | "OnActiveSec" | "OnBootSec" | "OnStartupSec" | "OnUnitActiveSec"
            | "OnUnitInactiveSec"
                if value.is_empty() =>
            {
                calendars.clear();
                relative.clear();
            }
            "OnCalendar" => calendars.push((line, value.to_owned())),
            "OnActiveSec" => relative.push((line, format!("{value} after its start"))),
            "OnBootSec" => relative.push((line, format!("{value} after boot"))),
            "OnStartupSec" => {
                relative.push((line, format!("{value} after the start of systemd")));
            }
            "OnUnitActiveSec" => relative.push((line, format!("{value} after the last start"))),
            "OnUnitInactiveSec" => relative.push((line, format!("{value} after the last end"))),
            "RandomizedDelaySec" => delay = time_span(value).unwrap_or(0),
            _ => {}
        }
    }
    for (line, expression) in calendars {
        if expression.contains('%') {
            relative.push((line, "at a time that depends on the unit".to_owned()));
            continue;
        }
        let entry = Entry {
            system: System::Systemd,
            expression: &expression,
            zone: &defaults.machine,
            line,
            name: Some(unit.clone()),
        };
        if let Some(job) = found.add(&text, entry, &defaults.zones) {
            job.delay = delay;
        }
    }
    for (line, when) in relative {
        let allowed = text.allowed(line);
        found.jobs.push(Job {
            place: text.place(line),
            name: Some(unit.clone()),
            system: System::Systemd,
            expression: text.lines[line - 1].trim().to_owned(),
            zone: Rc::clone(&defaults.machine),
            timing: Timing::Unforeseen(when),
            delay,
            idle: None,
            allowed,
        });
    }
}

/// The lines that say something, with continued lines joined.
fn statements(lines: &[&str]) -> Vec<(usize, String)> {
    let mut statements: Vec<(usize, String)> = Vec::new();
    let mut continued = false;
    for (line, text) in (1..).zip(lines) {
        let text = text.trim();
        if text.starts_with(['#', ';']) || (text.is_empty() && !continued) {
            continue;
        }
        let (part, goes_on) = match text.strip_suffix('\\') {
            Some(part) => (part.trim_end(), true),
            None => (text, false),
        };
        match statements.last_mut().filter(|_| continued) {
            Some((_, statement)) => {
                statement.push(' ');
                statement.push_str(part);
            }
            None => statements.push((line, part.to_owned())),
        }
        continued = goes_on;
    }
    statements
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
