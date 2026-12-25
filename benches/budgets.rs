//! Measures the budgets of `docs/brief.md` and fails when one is exceeded.
#![forbid(unsafe_code)]

use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

const BINARY: &str = env!("CARGO_BIN_EXE_clockslip");
const STARTS: usize = 200;
const ROUNDS: usize = 5;
const SCHEDULES: usize = 10_000;
const MAX_START: Duration = Duration::from_millis(50);
const MAX_CHECK: Duration = Duration::from_secs(1);

fn main() -> ExitCode {
    match measure() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) | Err(_) => ExitCode::FAILURE,
    }
}

/// Returns whether every budget is met.
fn measure() -> io::Result<bool> {
    let mut out = io::stdout().lock();
    let mut starts: Vec<Duration> = (0..STARTS).map(|_| time(&["--version"])).collect();
    starts.sort();
    let (start, longest) = (starts[STARTS * 99 / 100], starts[STARTS - 1]);
    writeln!(
        out,
        "start, 99th percentile: {start:?}, maximum: {longest:?}"
    )?;

    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let crontab = directory.join("budgets.crontab");
    std::fs::write(&crontab, schedules())?;
    let crontab = crontab.to_string_lossy();
    let arguments = ["check", "--timezone", "Europe/Berlin", &*crontab];
    let mut checks: Vec<Duration> = (0..ROUNDS).map(|_| time(&arguments)).collect();
    checks.sort();
    let (check, slowest) = (checks[ROUNDS / 2], checks[ROUNDS - 1]);
    writeln!(
        out,
        "check of {SCHEDULES} schedules: {check:?}, slowest: {slowest:?}"
    )?;

    let is_within = start < MAX_START && check < MAX_CHECK;
    writeln!(
        out,
        "{}",
        if is_within {
            "within budget"
        } else {
            "OVER BUDGET"
        }
    )?;
    Ok(is_within)
}

/// A crontab in which no two schedules are the same and most run often.
fn schedules() -> String {
    let line = |number: usize| {
        let (minute, hour) = (number % 60, number / 60 % 24);
        let day = number / 1440 + 1;
        format!("{minute}-59/3 {hour}-23 {day}-31 * * job\n")
    };
    (0..SCHEDULES).map(line).collect()
}

fn time(arguments: &[&str]) -> Duration {
    let start = Instant::now();
    let status = Command::new(BINARY)
        .args(arguments)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("the program starts");
    assert!(status.code().is_some(), "the program ends by itself");
    start.elapsed()
}
