//! Finds the files that hold schedules and reads them.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::finding::Code;
use crate::found::{Defaults, Found, TEMPLATE, Text, is_template};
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
fn read_input(format: Option<Format>, defaults: &Defaults, found: &mut Found) {
    found.named = true;
    let name = Rc::from("-");
    match read_text(io::stdin().lock()) {
        Ok(content) => read_named(&name, &content, format, defaults, found),
        Err(error) => found.problems.push(format!("standard input: {error}")),
    }
}

/// Reads files, and everything with schedules in directories.
pub fn read_paths(
    paths: &[PathBuf],
    format: Option<Format>,
    defaults: &Defaults,
    found: &mut Found,
) {
    let roots = paths.iter().filter_map(|path| fs::canonicalize(path).ok());
    let roots: Vec<PathBuf> = roots.collect();
    for path in paths {
        if path.as_os_str() == "-" {
            read_input(format, defaults, found);
        } else {
            read_path(path, &roots, format, defaults, found);
        }
    }
}

fn read_path(
    path: &Path,
    roots: &[PathBuf],
    format: Option<Format>,
    defaults: &Defaults,
    found: &mut Found,
) {
    found.named = !path.is_dir();
    if !found.named {
        for file in files_below(path, roots, defaults, found) {
            read_found(&file, defaults, found);
        }
        return;
    }
    let name = shown(path);
    match open(path).and_then(read_text) {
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
        let hint = if is_template(content) {
            format!(". Perhaps {TEMPLATE}")
        } else {
            String::new()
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
            if !is_json(path) || File::open(path).and_then(mentions_kind).unwrap_or(true) {
                found.leave_out(&name, &error.to_string());
            }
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
        None if is_json(path) && manifest::names_kind(&content) => Format::Manifest,
        None if !is_json(path) && manifest::is_likely(&content) => Format::Manifest,
        None => return,
    };
    match parse(&name, &content, format, defaults, found) {
        Ok(()) => {}
        Err(_) if is_template(&content) => found.leave_out(&name, TEMPLATE),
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
    let mut lost = found.alike();
    crontab::read(name, content, crontab::Kind::System, defaults, &mut lost);
    let lines = lost.jobs.iter().map(|job| job.place.line);
    let Some(line) = lines
        .chain(lost.findings.iter().map(|finding| finding.place.line))
        .min()
    else {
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

/// Opens a file that was named. Opening a pipe would wait for a writer, except
/// where the shell puts one in place of a file.
fn open(path: &Path) -> io::Result<File> {
    let is_file = fs::metadata(path)?.is_file();
    let of_system = ["/dev", "/proc"]
        .iter()
        .any(|start| path.starts_with(start));
    if is_file || of_system {
        File::open(path)
    } else {
        let reason = "this is a pipe, a socket or a device. - reads standard input";
        Err(io::Error::new(io::ErrorKind::InvalidInput, reason))
    }
}

/// Whether a file of any size has the word in it. Large files of data are common
/// and not worth a message.
fn mentions_kind(source: impl Read) -> io::Result<bool> {
    const WORD: &[u8] = b"CronJob";
    let mut source = BufReader::new(source);
    let mut matched = 0;
    loop {
        let bytes = source.fill_buf()?;
        if bytes.is_empty() {
            return Ok(false);
        }
        for byte in bytes {
            let goes_on = byte.eq_ignore_ascii_case(&WORD[matched]);
            matched = if goes_on {
                matched + 1
            } else {
                usize::from(byte.eq_ignore_ascii_case(&WORD[0]))
            };
            if matched == WORD.len() {
                return Ok(true);
            }
        }
        let length = bytes.len();
        source.consume(length);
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
    } else if manifest::is_likely(content) || starts("apiVersion:") {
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
/// followed where cron does it, and named when they lead to anything else that
/// is not looked at.
fn files_below(
    root: &Path,
    roots: &[PathBuf],
    defaults: &Defaults,
    found: &mut Found,
) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut links = Vec::new();
    let mut directories = vec![root.to_owned()];
    while let Some(directory) = directories.pop() {
        let entries = fs::read_dir(&directory).and_then(Iterator::collect::<io::Result<Vec<_>>>);
        let entries = match entries {
            Ok(entries) => entries,
            Err(error) => {
                found
                    .problems
                    .push(format!("{}: {error}", shown(&directory)));
                continue;
            }
        };
        for entry in entries {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if SKIPPED.iter().any(|name| entry.file_name() == *name) {
                continue;
            }
            if kind.is_dir() {
                directories.push(path);
            } else if kind.is_symlink() {
                match fs::metadata(&path) {
                    Ok(target) if target.is_file() && cron_follows(&path, defaults) => {
                        files.push(path);
                    }
                    _ => links.push(path),
                }
            } else if kind.is_file() && may_hold_schedules(&path) {
                files.push(path);
            }
        }
    }
    leave_out_links(roots, links, found);
    files.sort();
    files
}

/// Whether cron reads the file that a link leads to. Debian's cron does not do
/// it for the crontabs of users.
fn cron_follows(link: &Path, defaults: &Defaults) -> bool {
    match by_name(link) {
        Some(PART) => folder(link) != "etc",
        Some(Format::Crontab(_)) => defaults.cron == System::Cronie && folder(link) == "cron",
        _ => false,
    }
}

/// How many links are named.
const NAMED: usize = 5;

/// Names the links that lead to schedules, or to a directory that could hold
/// some, unless these are read at their own place.
fn leave_out_links(roots: &[PathBuf], mut links: Vec<PathBuf>, found: &mut Found) {
    let is_read = |target: &Path| roots.iter().any(|root| target.starts_with(root));
    links.retain(|link| {
        let by_name = by_name(link);
        let Ok(target) = fs::canonicalize(link) else {
            return by_name.is_some();
        };
        if target.is_dir() {
            let is_special = link.file_name().is_some_and(|name| name == "cron.d");
            return is_special || !is_read(&target);
        }
        let holds = by_name.is_some()
            || may_hold_schedules(link)
                && open(&target)
                    .and_then(read_text)
                    .is_ok_and(|content| manifest::is_likely(&content));
        holds && !is_read(&target)
    });
    links.sort();
    let Some(first) = links.first() else {
        return;
    };
    let shown = |link: &PathBuf| shown(link).to_string();
    let mut names: Vec<String> = links.iter().take(NAMED).map(shown).collect();
    if links.len() > NAMED {
        names.push(format!("{} more", links.len() - NAMED));
    }
    let reason = match links.len() {
        1 if fs::metadata(first).is_err() => "it is a link to nothing",
        1 => "it is a link that leads elsewhere",
        _ => "they are links that lead elsewhere",
    };
    found.leave_out(&names.join(", "), reason);
}

fn may_hold_schedules(path: &Path) -> bool {
    let is_yaml = path
        .extension()
        .is_some_and(|end| end == "yml" || end == "yaml");
    is_yaml || is_json(path) || by_name(path).is_some()
}

fn is_json(path: &Path) -> bool {
    path.extension().is_some_and(|end| end == "json")
}
