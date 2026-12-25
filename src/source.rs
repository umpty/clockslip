//! Finds the files that hold schedules and reads them.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::finding::Code;
use crate::found::{Defaults, Found, Text};
use crate::job::System;
use crate::yaml::Broken;
use crate::{crontab, manifest, timer, workflow};

/// Files of schedules are small. A larger one is something else.
const LARGEST_FILE: u64 = 8 * 1024 * 1024;
const SKIPPED: [&str; 2] = [".git", "node_modules"];

/// The formats that are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Crontab(crontab::Kind),
    Timer,
    Manifest,
    Workflow,
}

/// A file in `cron.d`.
const PART: Format = Format::Crontab(crontab::Kind::System);

/// Reads standard input.
pub fn read_input(format: Option<Format>, defaults: &Defaults, found: &mut Found) {
    let name = Rc::from("-");
    match read_text(io::stdin().lock()) {
        Ok(content) => read_named(&name, &content, format, defaults, found),
        Err(error) => found.problems.push(format!("standard input: {error}")),
    }
}

/// Reads a file, or everything with schedules in a directory.
pub fn read_path(path: &Path, format: Option<Format>, defaults: &Defaults, found: &mut Found) {
    if path.is_dir() {
        for file in files_below(path, &mut found.problems) {
            read_found(&file, defaults, found);
        }
        return;
    }
    let name = shown(path);
    match File::open(path).and_then(read_text) {
        Ok(content) => match format.or_else(|| by_name(path)) {
            Some(PART) if !is_read(path, defaults) => read_unread(&name, &content, defaults, found),
            format => read_named(&name, &content, format, defaults, found),
        },
        Err(error) => found.problems.push(format!("{name}: {error}")),
    }
}

/// Reads a file that was named, whatever it holds.
fn read_named(
    name: &Rc<str>,
    content: &str,
    format: Option<Format>,
    defaults: &Defaults,
    found: &mut Found,
) {
    let Some(format) = format.or_else(|| by_content(content)) else {
        found.problems.push(format!(
            "{name}: this is not a crontab, a timer, a CronJob or a workflow"
        ));
        return;
    };
    if let Err(broken) = parse(name, content, format, defaults, found) {
        let hint = if content.contains("{{") {
            ". It is a template, so check what it renders to"
        } else {
            ""
        };
        found.problems.push(format!("{name}: {broken}{hint}"));
    }
}

/// Reads a file that was come across in a directory.
fn read_found(path: &Path, defaults: &Defaults, found: &mut Found) {
    let name = shown(path);
    let content = match File::open(path).and_then(read_text) {
        Ok(content) => content,
        Err(error) if error.kind() == io::ErrorKind::FileTooLarge && by_name(path).is_none() => {
            found
                .skipped
                .push(format!("{name}: left out, because {error}"));
            return;
        }
        Err(error) => {
            found.problems.push(format!("{name}: {error}"));
            return;
        }
    };
    let format = match by_name(path) {
        Some(PART) if !is_read(path, defaults) => {
            read_unread(&name, &content, defaults, found);
            return;
        }
        Some(format) => format,
        None if content.contains("CronJob") => Format::Manifest,
        None => return,
    };
    match parse(&name, &content, format, defaults, found) {
        Ok(()) => {}
        Err(_) if format == Format::Manifest && content.contains("{{") => {
            found.skipped.push(format!(
                "{name}: left out, because it is a template. Check what it renders to"
            ));
        }
        Err(broken) => found.problems.push(format!("{name}: {broken}")),
    }
}

fn parse(
    name: &Rc<str>,
    content: &str,
    format: Format,
    defaults: &Defaults,
    found: &mut Found,
) -> Result<(), Broken> {
    match format {
        Format::Crontab(kind) => crontab::read(name, content, kind, defaults, found),
        Format::Timer => timer::read(name, content, defaults, found),
        Format::Manifest => manifest::read(name, content, defaults, found)?,
        Format::Workflow => workflow::read(name, content, defaults, found)?,
    }
    Ok(())
}

/// Whether cron reads a file with this name in `cron.d`.
fn is_read(path: &Path, defaults: &Defaults) -> bool {
    let name = path.file_name().and_then(|name| name.to_str());
    name.is_some_and(|name| crontab::reads_name(defaults.cron, name))
}

/// Reads a file in `cron.d` that cron passes over because of its name, to
/// report the jobs that are lost.
fn read_unread(name: &Rc<str>, content: &str, defaults: &Defaults, found: &mut Found) {
    let mut lost = Found::default();
    crontab::read(name, content, crontab::Kind::System, defaults, &mut lost);
    let Some(line) = lost.jobs.first().map(|job| job.place.line) else {
        return;
    };
    let rule = if defaults.cron == System::Debian {
        "has only letters, digits, - and _"
    } else {
        "does not start with . or # and does not end with ~, .rpmsave, .rpmorig or .rpmnew"
    };
    let cron = defaults.cron.name();
    let message = format!("{cron} does not read this file. A name in cron.d {rule}");
    let text = Text::new(name, content, &mut found.problems);
    found.note(&text, line, defaults.cron, Code::Ignored, message);
    for mut job in lost.jobs {
        job.idle = Some("cron does not read a file with this name".to_owned());
        found.jobs.push(job);
    }
}

fn read_text(source: impl Read) -> io::Result<String> {
    let mut bytes = Vec::new();
    source.take(LARGEST_FILE + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LARGEST_FILE {
        let reason = "it is larger than 8 MiB";
        return Err(io::Error::new(io::ErrorKind::FileTooLarge, reason));
    }
    Ok(match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => String::from_utf8_lossy(error.as_bytes()).into_owned(),
    })
}

/// How a path is shown.
fn shown(path: &Path) -> Rc<str> {
    let short = path.strip_prefix(".").unwrap_or(path);
    short.to_string_lossy().into()
}

fn folder(path: &Path) -> &str {
    let folder = path.parent().and_then(Path::file_name);
    folder.and_then(|name| name.to_str()).unwrap_or_default()
}

/// Tells the format from the name of a file and of its directory.
fn by_name(path: &Path) -> Option<Format> {
    // Inside cron.d the path of a file does not name the directory.
    let path = &std::path::absolute(path).ok()?;
    let name = path.file_name()?.to_str()?;
    let extension = path
        .extension()
        .and_then(|end| end.to_str())
        .unwrap_or_default();
    let is_yaml = matches!(extension, "yml" | "yaml");
    let above = path.parent().map_or("", folder);
    match folder(path) {
        "cron.d" => return Some(Format::Crontab(crontab::Kind::System)),
        "crontabs" => return Some(Format::Crontab(crontab::Kind::User)),
        "cron" if above == "spool" => return Some(Format::Crontab(crontab::Kind::User)),
        "etc" if name == "crontab" => return Some(Format::Crontab(crontab::Kind::System)),
        "workflows" if above == ".github" && is_yaml => return Some(Format::Workflow),
        folder if folder.ends_with(".timer.d") && extension == "conf" => {
            return Some(Format::Timer);
        }
        _ => {}
    }
    match extension {
        "timer" => Some(Format::Timer),
        "crontab" | "cron" => Some(Format::Crontab(crontab::Kind::User)),
        _ if name == "crontab" => Some(Format::Crontab(crontab::Kind::User)),
        _ => None,
    }
}

/// Tells the format from what a file holds.
fn by_content(content: &str) -> Option<Format> {
    let mut lines = content.lines().map(str::trim_end);
    let starts = |start: &str| content.lines().any(|line| line.starts_with(start));
    if lines.any(|line| line == "[Timer]") {
        Some(Format::Timer)
    } else if content.contains("CronJob") {
        Some(Format::Manifest)
    } else if ["on:", "\"on\":", "'on':"].into_iter().any(starts) {
        Some(Format::Workflow)
    } else {
        let mut lines = content.lines().map(str::trim_start);
        let empty = content.trim().is_empty();
        let entry =
            |line: &str| line.starts_with(|c: char| c.is_ascii_digit() || "*@~".contains(c));
        (empty || lines.any(entry)).then_some(Format::Crontab(crontab::Kind::User))
    }
}

/// The files that may hold schedules, in the order of their names. Links are
/// not followed.
fn files_below(directory: &Path, problems: &mut Vec<String>) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut directories = vec![directory.to_owned()];
    while let Some(directory) = directories.pop() {
        let entries = fs::read_dir(&directory).and_then(Iterator::collect::<io::Result<Vec<_>>>);
        let entries = match entries {
            Ok(entries) => entries,
            Err(error) => {
                problems.push(format!("{}: {error}", shown(&directory)));
                continue;
            }
        };
        for entry in entries {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() && !SKIPPED.iter().any(|name| entry.file_name() == *name) {
                directories.push(path);
            } else if kind.is_file() && may_hold_schedules(&path) {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

fn may_hold_schedules(path: &Path) -> bool {
    let is_yaml = path
        .extension()
        .is_some_and(|end| end == "yml" || end == "yaml");
    is_yaml || by_name(path).is_some()
}
