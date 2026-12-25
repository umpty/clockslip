//! Output, as text for people and as JSON for programs.

use std::io::{self, Write};

use serde::Serialize;

use crate::civil::{DAY, Date, HOUR, MINUTE, SECOND};
use crate::engine::{Kind, Run};
use crate::finding::{Code, Finding};
use crate::job::{Job, Place, System, Timing};
use crate::zone::Zone;

/// The next runs of one job.
pub struct Listed<'a> {
    pub job: &'a Job,
    pub runs: Vec<Run>,
}

#[derive(Serialize)]
struct JobRecord<'a> {
    file: Option<&'a str>,
    line: Option<usize>,
    name: Option<&'a str>,
    system: System,
    expression: &'a str,
    timezone: &'a str,
    runs: Vec<RunRecord>,
    /// Why there are no runs to show.
    when: Option<&'a str>,
    random_delay: u64,
}

#[derive(Serialize)]
struct RunRecord {
    at: String,
    planned: String,
    kind: &'static str,
}

#[derive(Serialize)]
struct FindingRecord<'a> {
    file: Option<&'a str>,
    line: Option<usize>,
    code: Code,
    advice: bool,
    system: System,
    expression: Option<&'a str>,
    message: &'a str,
    at: Option<String>,
}

const NEVER: &str = "never";

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::OnTime => "on-time",
        Kind::Late => "late",
        Kind::Again => "again",
    }
}

fn line_of(place: &Place) -> Option<usize> {
    place.file.as_ref().map(|_| place.line)
}

/// Why a job has no runs, when that is so.
fn reason<'a>(listed: &Listed<'a>) -> Option<&'a str> {
    match (&listed.job.idle, &listed.job.timing) {
        (Some(idle), _) => Some(idle),
        (None, Timing::Unforeseen(when)) => Some(when),
        _ => listed.runs.is_empty().then_some(NEVER),
    }
}

/// Writes one JSON object per line for each job.
pub fn jobs_as_json(jobs: &[Listed], out: &mut impl Write) -> io::Result<()> {
    for listed in jobs {
        let job = listed.job;
        let record = |run: &Run| RunRecord {
            at: with_offset(run.at, &job.zone),
            planned: date_and_time(run.planned, 'T'),
            kind: kind_name(run.kind),
        };
        write_json(
            &JobRecord {
                file: job.place.file.as_deref(),
                line: line_of(&job.place),
                name: job.name.as_deref(),
                system: job.system,
                expression: &job.expression,
                timezone: job.zone.name(),
                runs: listed.runs.iter().map(record).collect(),
                when: reason(listed),
                random_delay: job.delay,
            },
            out,
        )?;
    }
    Ok(())
}

/// Writes one JSON object per line for each finding.
pub fn findings_as_json(findings: &[Finding], out: &mut impl Write) -> io::Result<()> {
    for finding in findings {
        let at = finding.at.as_ref();
        write_json(
            &FindingRecord {
                file: finding.place.file.as_deref(),
                line: line_of(&finding.place),
                code: finding.code,
                advice: finding.code.is_advice(),
                system: finding.system,
                expression: finding.expression.as_deref(),
                message: &finding.message,
                at: at.map(|(at, zone)| with_offset(*at, zone)),
            },
            out,
        )?;
    }
    Ok(())
}

fn write_json(record: &impl Serialize, out: &mut impl Write) -> io::Result<()> {
    serde_json::to_writer(&mut *out, record)?;
    out.write_all(b"\n")
}

/// Writes one line for each run, in the order of time. Jobs without a run
/// that can be told follow.
pub fn jobs_as_text(jobs: &[Listed], now: i64, out: &mut impl Write) -> io::Result<()> {
    let mut rows: Vec<(i64, [String; 5])> = Vec::new();
    for listed in jobs {
        let job = listed.job;
        let mut row = |at: i64, time: String, zone: &str, from_now: String, note: &str| {
            let place = [
                on_one_line(&job.expression),
                whereabouts(job),
                note.to_owned(),
            ];
            let [expression, place, note] = place;
            let place = if note.is_empty() {
                place
            } else {
                format!("{place}  {note}")
            };
            rows.push((at, [time, zone.to_owned(), from_now, expression, place]));
        };
        if let Some(reason) = reason(listed) {
            row(i64::MAX, plain(reason), "", String::new(), "");
        }
        for run in &listed.runs {
            let time = for_people(run.at, &job.zone);
            row(
                run.at,
                time,
                job.zone.name(),
                distance(run.at - now),
                &note(job, run),
            );
        }
    }
    rows.sort_by_key(|(at, _)| *at);
    let widths: Vec<usize> = (0..4)
        .map(|column| {
            rows.iter()
                .map(|(_, row)| row[column].chars().count())
                .max()
        })
        .map(Option::unwrap_or_default)
        .collect();
    for (_, row) in &rows {
        let cells = row.iter().zip(&widths);
        let cells: Vec<String> = cells
            .map(|(cell, width)| format!("{cell:width$}  "))
            .collect();
        let line = cells.concat() + &row[4];
        writeln!(out, "{}", line.trim_end())?;
    }
    Ok(())
}

/// Writes one line for each finding.
pub fn findings_as_text(findings: &[Finding], out: &mut impl Write) -> io::Result<()> {
    for finding in findings {
        let place = match &finding.place.file {
            Some(file) => format!("{}:{}: ", plain(file), finding.place.line),
            None => String::new(),
        };
        let expression = finding
            .expression
            .as_deref()
            .filter(|text| !text.is_empty());
        let expression =
            expression.map_or(String::new(), |text| format!("{}: ", on_one_line(text)));
        let message = shortened(&plain(&finding.message), LONGEST_MESSAGE);
        let code = finding.code.name();
        let kind = if finding.code.is_advice() {
            " (advice)"
        } else {
            ""
        };
        writeln!(out, "{place}{code}{kind}: {expression}{message}")?;
    }
    Ok(())
}

fn whereabouts(job: &Job) -> String {
    let place = match &job.place.file {
        Some(file) => format!("{}:{}", plain(file), job.place.line),
        None => job.system.name().to_owned(),
    };
    match &job.name {
        Some(name) if job.system != System::Systemd => format!("{place}  {}", plain(name)),
        _ => place,
    }
}

fn note(job: &Job, run: &Run) -> String {
    let time = date_and_time(run.planned, ' ');
    let time = time.strip_suffix(":00").unwrap_or(&time);
    let time = time.split(' ').next_back().unwrap_or_default();
    let mut notes = Vec::new();
    match run.kind {
        Kind::OnTime => {}
        Kind::Late => notes.push(format!("late, there is no {time}")),
        Kind::Again => notes.push(format!("second {time}")),
    }
    if job.delay > 0 {
        let delay = i64::try_from(job.delay).unwrap_or(i64::MAX / SECOND);
        notes.push(format!(
            "up to {} later",
            amount(delay.saturating_mul(SECOND))
        ));
    }
    if notes.is_empty() {
        String::new()
    } else {
        format!("({})", notes.join(", "))
    }
}

/// The longest schedule and message that are shown to people, in characters.
const LONGEST_SCHEDULE: usize = 80;
const LONGEST_MESSAGE: usize = 800;

/// A schedule on one line, without the tabs that align it in its file.
fn on_one_line(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().take(LONGEST_SCHEDULE).collect();
    shortened(&plain(&words.join(" ")), LONGEST_SCHEDULE)
}

fn shortened(text: &str, longest: usize) -> String {
    match text.char_indices().nth(longest) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text.to_owned(),
    }
}

/// Shows text from a file without the characters that steer a terminal.
fn plain(text: &str) -> String {
    let is_plain = |character: char| !character.is_control() && !is_reordering(character);
    if text.chars().all(is_plain) {
        return text.to_owned();
    }
    let show = |character: char| {
        if is_plain(character) {
            character.to_string()
        } else {
            character.escape_unicode().to_string()
        }
    };
    text.chars().map(show).collect()
}

/// Whether a character changes the direction in which text is shown.
fn is_reordering(character: char) -> bool {
    matches!(character, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn weekday(at: i64, zone: &Zone) -> &'static str {
    let day = Date::of(zone.local(at)).weekday();
    let names = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    names[usize::try_from(day).unwrap_or_default()]
}

fn for_people(at: i64, zone: &Zone) -> String {
    let time = date_and_time(zone.local(at), ' ');
    let time = time.strip_suffix(":00").unwrap_or(&time);
    format!("{} {time} {}", weekday(at, zone), offset(at, zone))
}

/// An instant in the notation of RFC 3339.
fn with_offset(at: i64, zone: &Zone) -> String {
    let local = date_and_time(zone.local(at), 'T');
    format!("{local}{}", offset(at, zone))
}

fn offset(at: i64, zone: &Zone) -> String {
    let offset = zone.offset_at(at);
    let sign = if offset < 0 { '-' } else { '+' };
    let (hours, minutes) = (offset.abs() / HOUR, offset.abs() % HOUR / MINUTE);
    format!("{sign}{hours:02}:{minutes:02}")
}

/// A local time. Seconds are shown when there are any.
fn date_and_time(local: i64, separator: char) -> String {
    let date = Date::of(local);
    let time = local.rem_euclid(DAY);
    let (hour, minute, rest) = (time / HOUR, time % HOUR / MINUTE, time % MINUTE);
    let text = format!(
        "{:04}-{:02}-{:02}{separator}{hour:02}:{minute:02}:{:02}",
        date.year,
        date.month,
        date.day,
        rest / SECOND
    );
    if rest % SECOND == 0 {
        text
    } else {
        format!("{text}.{:06}", rest % SECOND)
    }
}

fn distance(time: i64) -> String {
    format!("in {}", amount(time.max(0)))
}

/// An amount of time in its largest unit, rounded down.
fn amount(time: i64) -> String {
    let units = [
        (DAY, "day"),
        (HOUR, "hour"),
        (MINUTE, "minute"),
        (SECOND, "second"),
    ];
    let (size, name) = units
        .into_iter()
        .find(|(size, _)| time >= *size)
        .unwrap_or((SECOND, "second"));
    let count = time / size;
    format!("{count} {name}{}", if count == 1 { "" } else { "s" })
}

/// An amount of things.
pub fn count(number: usize, name: &str) -> String {
    format!("{number} {name}{}", if number == 1 { "" } else { "s" })
}
