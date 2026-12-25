//! The command line: arguments in, output and exit code out.

use std::fmt::Display;
use std::io::{self, BufWriter, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;

use clap::{Args, CommandFactory, Parser, Subcommand, ValueEnum};
use jiff::Timestamp;
use jiff::civil::DateTime;
use jiff::tz::TimeZone;

use crate::check::check;
use crate::civil::Date;
use crate::crontab;
use crate::finding::{Code, Finding};
use crate::found::{Defaults, Found};
use crate::job::{self, Job, Place, System, Timing};
use crate::report::{self, Listed, count};
use crate::source::{self, Format};
use crate::zone::{FIRST_YEAR, Zone, Zones};

const WRONG_USAGE: u8 = 2;
const NOT_FINISHED: u8 = 3;
/// The last year from which runs are looked for.
const LAST_START: i64 = 2099;
/// How many runs are shown for a single schedule.
const RUNS_OF_ONE: u16 = 5;
const MOST_RUNS: i64 = 10_000;

const HELP: &str = "\
Reads crontabs, files in cron.d, systemd timers, CronJobs of Kubernetes and
workflows of GitHub Actions. A directory is searched for all of them. Links are
followed in cron.d only, as cron does. What is left out is named: templates,
patches without a schedule, and links that lead elsewhere.

Examples:
  clockslip next /etc/cron.d /usr/lib/systemd/system
  clockslip next -e '30 2 * * *' --timezone Europe/Berlin
  clockslip check

Exit codes:
  0  done, and for check: nothing found, or only advice
  1  check found something that is wrong, or another command failed
  2  wrong usage
  3  check could not read or write something";

const NEXT_HELP: &str = "\
Runs are listed in the order of time. Each comes with its offset from UTC, its
time zone and the place of the schedule. Schedules without a time come last.

With --json every line is one schedule:
  file, line    where it is, null for --expression
  name          of the CronJob, workflow or unit, null when there is none
  system        debian, cronie, systemd, kubernetes or github
  expression    the schedule as it is written
  timezone      the time zone that it runs in
  runs          the next runs: at, the time with its offset, planned, the local
                time in the schedule, and kind: on-time, late when the planned
                time does not exist on that day, or again when it comes twice
  when          why there are no runs, such as at boot, suspended or never
  random_delay  seconds by which the system may delay a run

Examples:
  clockslip next /etc/crontab /etc/cron.d
  clockslip next -e '*:0/30' --system systemd --from 2027-10-31 --count 8
  crontab -l | clockslip next -";

/// Tells when schedules really run
#[derive(Debug, Parser)]
#[command(name = "clockslip", version, about = env!("CARGO_PKG_DESCRIPTION"), after_help = HELP)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// List when schedules run next
    #[command(after_help = NEXT_HELP)]
    Next(Next),
    /// Report schedules that surprise, and exit with 1 when something is wrong
    #[command(after_help = check_help())]
    Check(Check),
    /// Print the completion script for a shell
    Completions { shell: clap_complete::Shell },
    /// Print the manual page of the program or of one command
    Man { command: Option<Page> },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Page {
    Next,
    Check,
}

#[derive(Debug, Args)]
struct Next {
    #[command(flatten)]
    selection: Selection,
    /// Runs to show for each schedule, by default 1, or 5 when only one of them
    /// has any
    #[arg(long, short = 'n', value_name = "NUMBER", value_parser = clap::value_parser!(u16).range(1..=MOST_RUNS))]
    count: Option<u16>,
}

#[derive(Debug, Args)]
struct Check {
    #[command(flatten)]
    selection: Selection,
    /// Leave out findings of these kinds, separated by commas
    #[arg(
        long,
        value_name = "KINDS",
        value_delimiter = ',',
        hide_possible_values = true
    )]
    allow: Vec<Code>,
    /// Report when this many jobs start at the same minute
    #[arg(long, value_name = "NUMBER", default_value = "5", value_parser = clap::value_parser!(u16).range(2..))]
    same_minute: u16,
    /// Exit with 1 for advice too, and with 3 when something was left out
    #[arg(long)]
    strict: bool,
    /// Write only findings, errors and what was left out
    #[arg(long, short)]
    quiet: bool,
}

#[derive(Debug, Args)]
struct Selection {
    /// Files and directories to read, by default the current directory. - is
    /// standard input
    #[arg(value_name = "PATH")]
    paths: Vec<PathBuf>,
    /// Read this schedule instead of files
    #[arg(
        long,
        short,
        value_name = "SCHEDULE",
        conflicts_with = "paths",
        allow_hyphen_values = true
    )]
    expression: Vec<String>,
    /// The system of the schedules in --expression, and of files that are
    /// named, instead of what their name and content say
    #[arg(long, value_name = "SYSTEM")]
    system: Option<Notation>,
    /// The cron that reads crontabs: debian for Debian and Ubuntu, cronie for
    /// Fedora, Red Hat, SUSE and Arch
    #[arg(long, value_name = "CRON", default_value = "debian")]
    cron: Flavour,
    /// The time zone of schedules that do not name one, by default that of this
    /// machine for crontabs and timers, and UTC for Kubernetes. Workflows of
    /// GitHub are in UTC when they name none
    #[arg(long, value_name = "ZONE")]
    timezone: Option<String>,
    /// Look ahead from this time instead of now, such as 2027-03-14 or
    /// 2027-03-14T01:00:00-05:00
    #[arg(long, value_name = "TIME")]
    from: Option<String>,
    /// Write one JSON object per line
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Notation {
    Cron,
    Systemd,
    Kubernetes,
    Github,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Flavour {
    Debian,
    Cronie,
}

fn check_help() -> String {
    use std::fmt::Write;

    let mut help = String::from("Kinds of findings:\n");
    for value in Code::value_variants() {
        let Some(shown) = value.to_possible_value() else {
            continue;
        };
        let about = shown.get_help().map(ToString::to_string);
        let about = about.unwrap_or_default();
        let mark = if value.is_advice() { "*" } else { "" };
        let name = format!("{}{mark}", shown.get_name());
        let _ = writeln!(help, "  {name:<16} {about}");
    }
    help.push_str(
        "
Those with * are advice: the schedule does what it says. They do not change the
exit code, unless --strict is given.

A comment on the line or right above it permits a kind for one schedule:
  # clockslip: allow day-or

The names of users in cron.d and /etc/crontab are not looked up. Numbers, days
and well known commands that stand there are reported. Cron does not start the
job of a user that does not exist, and Debian's cron ignores the whole file.

Changes of the clock are looked at 5 years ahead, and jobs at the same minute
8 days.

With --json every line is one finding:
  file, line  where it is, null for --expression
  code        the kind
  advice      whether it is advice
  system      debian, cronie, systemd, kubernetes or github
  expression  the schedule, null when the finding is not about one
  message     what is wrong, for people
  at          the first run that it is about, null when there is none

Examples:
  clockslip check --timezone Europe/Berlin deploy .github/workflows
  clockslip check --allow github-delay --json",
    );
    help
}

/// Runs the program with the arguments of the process.
pub fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => return explain(&error),
    };
    let unfinished = match cli.command {
        Command::Check(_) => ExitCode::from(NOT_FINISHED),
        _ => ExitCode::FAILURE,
    };
    let result = match cli.command {
        Command::Next(next) => run_next(&next),
        Command::Check(check) => run_check(&check),
        Command::Completions { shell } => print(&completions(shell)),
        Command::Man { command } => manual(command).and_then(|page| print(&page)),
    };
    match result {
        Ok(code) => code,
        Err(Failure::Usage(message)) => {
            complain(&message);
            let _ = writeln!(io::stderr(), "\n{}", usage());
            ExitCode::from(WRONG_USAGE)
        }
        Err(Failure::Output(error)) if error.kind() == io::ErrorKind::BrokenPipe => {
            ExitCode::SUCCESS
        }
        Err(Failure::Output(error)) => {
            complain(&format!("cannot write the output: {error}"));
            unfinished
        }
    }
}

/// Prints help and version to stdout, and wrong usage to stderr with the usage
/// line, which the parser leaves out for some errors.
fn explain(error: &clap::Error) -> ExitCode {
    let message = error.to_string();
    if !error.use_stderr() {
        return match io::stdout().write_all(message.as_bytes()) {
            Err(error) if error.kind() != io::ErrorKind::BrokenPipe => ExitCode::FAILURE,
            _ => ExitCode::SUCCESS,
        };
    }
    let mut stderr = io::stderr();
    let _ = stderr.write_all(message.as_bytes());
    if !message.contains("Usage: ") {
        let _ = writeln!(stderr, "\n{}", usage());
    }
    ExitCode::from(WRONG_USAGE)
}

/// The usage line of the command that was given, or of the program.
fn usage() -> clap::builder::StyledStr {
    let mut program = Cli::command();
    program.build();
    let name = std::env::args_os().nth(1).unwrap_or_default();
    match program.find_subcommand_mut(name) {
        Some(command) => command.render_usage(),
        None => program.render_usage(),
    }
}

enum Failure {
    Usage(String),
    Output(io::Error),
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::Output(error)
    }
}

/// Writes a message to stderr. There is nowhere to report a failure to do so.
fn complain(message: &impl Display) {
    let _ = writeln!(io::stderr(), "clockslip: {message}");
}

fn print(content: &[u8]) -> Result<ExitCode, Failure> {
    io::stdout().write_all(content)?;
    Ok(ExitCode::SUCCESS)
}

fn completions(shell: clap_complete::Shell) -> Vec<u8> {
    let mut script = Vec::new();
    clap_complete::generate(shell, &mut Cli::command(), "clockslip", &mut script);
    script
}

fn manual(page: Option<Page>) -> Result<Vec<u8>, Failure> {
    let mut program = Cli::command().disable_help_subcommand(true);
    program.build();
    let name = match page {
        None => None,
        Some(Page::Next) => Some("next"),
        Some(Page::Check) => Some("check"),
    };
    let command = match name.and_then(|name| program.find_subcommand(name)) {
        Some(command) => command.clone(),
        None => program,
    };
    let mut page = Vec::new();
    clap_mangen::Man::new(command).render(&mut page)?;
    Ok(page)
}

/// Reads what was selected, and tells the time to look ahead from and the zone of
/// the machine.
fn read(selection: &Selection) -> Result<(Found, i64, Rc<Zone>), Failure> {
    let zones = Zones::system();
    let given = selection.timezone.as_ref().map(|name| {
        zones
            .find(name)
            .map_err(|unknown| Failure::Usage(unknown.describe(name)))
    });
    let given = given.transpose()?;
    let utc = Rc::new(Zone::utc());
    let machine = given
        .clone()
        .unwrap_or_else(|| Rc::new(Zone::of_this_machine()));
    let from = match &selection.from {
        Some(text) => read_time(text, &machine).map_err(Failure::Usage)?,
        None => Timestamp::now().as_microsecond(),
    };
    let defaults = Defaults {
        zones,
        machine,
        controller: given.clone().unwrap_or_else(|| Rc::clone(&utc)),
        utc,
        cron: match selection.cron {
            Flavour::Debian => System::Debian,
            Flavour::Cronie => System::Cronie,
        },
    };
    let mut found = Found::default();
    if selection.expression.is_empty() {
        read_paths(selection, &defaults, &mut found);
    }
    for expression in &selection.expression {
        read_expression(expression, selection, given.as_ref(), &defaults, &mut found);
    }
    Ok((found, from, defaults.machine))
}

fn read_paths(selection: &Selection, defaults: &Defaults, found: &mut Found) {
    let format = selection.system.map(|system| match system {
        Notation::Cron => Format::Crontab(crontab::Kind::User),
        Notation::Systemd => Format::Timer,
        Notation::Kubernetes => Format::Manifest,
        Notation::Github => Format::Workflow,
    });
    let here = [PathBuf::from(".")];
    let paths = if selection.paths.is_empty() {
        &here
    } else {
        &selection.paths[..]
    };
    for path in paths {
        if path.as_os_str() == "-" {
            source::read_input(format, defaults, found);
        } else {
            source::read_path(path, format, defaults, found);
        }
    }
}

fn read_expression(
    expression: &str,
    selection: &Selection,
    given: Option<&Rc<Zone>>,
    defaults: &Defaults,
    found: &mut Found,
) {
    let (system, zone) = match selection.system.unwrap_or(Notation::Cron) {
        Notation::Cron => (defaults.cron, &defaults.machine),
        Notation::Systemd => (System::Systemd, &defaults.machine),
        Notation::Kubernetes => (System::Kubernetes, &defaults.controller),
        Notation::Github => (System::GitHub, given.unwrap_or(&defaults.utc)),
    };
    let expression = expression.trim();
    let place = Place {
        file: None,
        line: 0,
    };
    match job::read(system, expression, zone, &defaults.zones) {
        Ok((timing, zone)) => found.jobs.push(Job {
            place,
            name: None,
            system,
            expression: expression.to_owned(),
            zone,
            timing,
            delay: 0,
            idle: None,
            allowed: Vec::new(),
        }),
        Err(refused) => {
            let message = format!("{} refuses it: {refused}", system.name());
            found.findings.push(Finding {
                expression: Some(expression.to_owned()),
                ..Finding::new(place, system, Code::Invalid, message)
            });
        }
    }
}

/// Reads a time with an offset, or one on the clock of a zone.
fn read_time(text: &str, zone: &Zone) -> Result<i64, String> {
    let years = Date::new(FIRST_YEAR, 1, 2).midnight()..Date::new(LAST_START + 1, 1, 1).midnight();
    let within = |time: Timestamp| {
        let time = time.as_microsecond();
        let reason = || format!("{text} is not from {FIRST_YEAR} to {LAST_START}");
        years.contains(&time).then_some(time).ok_or_else(reason)
    };
    if let Ok(instant) = text.parse::<Timestamp>() {
        return within(instant);
    }
    let local = text.parse::<DateTime>().ok();
    let local = local.and_then(|local| TimeZone::UTC.to_timestamp(local).ok());
    let local = local.ok_or_else(|| {
        format!("{text:?} is not a time such as 2027-03-14 or 2027-03-14T01:00:00-05:00")
    })?;
    within(local).map(|local| zone.instant(local))
}

fn run_next(next: &Next) -> Result<ExitCode, Failure> {
    let (found, from, _) = read(&next.selection)?;
    let foreseen = |job: &&Job| job.idle.is_none() && !matches!(job.timing, Timing::Unforeseen(_));
    let is_single = found.jobs.iter().filter(foreseen).count() == 1;
    let count = next
        .count
        .unwrap_or(if is_single { RUNS_OF_ONE } else { 1 });
    let listed: Vec<Listed> = found
        .jobs
        .iter()
        .map(|job| Listed {
            job,
            runs: if job.idle.is_none() {
                job.runs(from).take(count.into()).collect()
            } else {
                Vec::new()
            },
        })
        .collect();
    let mut out = BufWriter::new(io::stdout().lock());
    if next.selection.json {
        report::jobs_as_json(&listed, &mut out)?;
    } else {
        report::jobs_as_text(&listed, from, &mut out)?;
    }
    out.flush()?;
    let stopped: Vec<Finding> = found
        .findings
        .into_iter()
        .filter(|f| f.code.stops())
        .collect();
    if !stopped.is_empty() {
        let mut text = Vec::new();
        report::findings_as_text(&stopped, &mut text)?;
        let _ = io::stderr().write_all(&text);
    }
    found
        .skipped
        .iter()
        .chain(&found.problems)
        .for_each(complain);
    if found.jobs.is_empty() && stopped.is_empty() && found.problems.is_empty() {
        complain(&"no schedules found");
    }
    Ok(if stopped.is_empty() && found.problems.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn run_check(options: &Check) -> Result<ExitCode, Failure> {
    let (found, from, machine) = read(&options.selection)?;
    let mut findings = found.findings;
    findings.extend(check(&found.jobs, from, options.same_minute.into()));
    findings.retain(|finding| !options.allow.contains(&finding.code));
    findings.sort_by(|one, other| (&one.place, one.code).cmp(&(&other.place, other.code)));
    let mut out = BufWriter::new(io::stdout().lock());
    if options.selection.json {
        report::findings_as_json(&findings, &mut out)?;
    } else {
        report::findings_as_text(&findings, &mut out)?;
    }
    out.flush()?;
    let left_out = found.skipped.iter();
    left_out.chain(&found.problems).for_each(complain);
    let advice = findings.iter().filter(|finding| finding.code.is_advice());
    let advice = advice.count();
    if !options.quiet {
        let of_advice = match advice {
            0 => String::new(),
            _ if advice == findings.len() => ", all of it advice".to_owned(),
            _ => format!(", {advice} of them advice"),
        };
        complain(&format!(
            "{}, {}{of_advice}{}",
            count(found.jobs.len(), "schedule"),
            count(findings.len(), "finding"),
            assumed_zone(&options.selection, &found.jobs, &machine)
        ));
    }
    let is_unfinished = !found.problems.is_empty() || options.strict && !found.skipped.is_empty();
    let is_wrong = findings.len() > advice || options.strict && advice > 0;
    Ok(if is_unfinished {
        ExitCode::from(NOT_FINISHED)
    } else if is_wrong {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

/// Names the time zone of this machine when schedules depend on it. In CI that is
/// mostly not the one of the server.
fn assumed_zone(options: &Selection, jobs: &[Job], machine: &Rc<Zone>) -> String {
    let depends = |job: &Job| match &job.timing {
        Timing::Cron(_) | Timing::Systemd(..) => Rc::ptr_eq(&job.zone, machine),
        Timing::CronElsewhere(..) => true,
        _ => false,
    };
    if options.timezone.is_some() || !jobs.iter().any(depends) {
        return String::new();
    }
    let zone = machine.name();
    format!(". Crontabs and timers were read in the time zone of this machine, {zone}")
}
