//! A schedule as it was found, and when it runs.

use std::fmt::{self, Display, Formatter};
use std::rc::Rc;

use crate::cron::{Cron, Refused};
use crate::engine::Run;
use crate::finding::Code;
use crate::systemd::{Clock, Expression};
use crate::vixie::{self, Flavour};
use crate::zone::{Zone, Zones};
use crate::{github, kubernetes, systemd};

/// The program that starts the job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum System {
    Debian,
    Cronie,
    Systemd,
    Kubernetes,
    GitHub,
}

impl System {
    /// How a message calls it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Debian => "Debian's cron",
            Self::Cronie => "cronie",
            Self::Systemd => "systemd",
            Self::Kubernetes => "Kubernetes",
            Self::GitHub => "GitHub",
        }
    }
}

/// Where something was found.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    /// Nothing for an expression from the command line.
    pub file: Option<Rc<str>>,
    pub line: usize,
}

impl Display for Place {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        let file = self.file.as_deref().unwrap_or("-");
        write!(formatter, "{file}:{}", self.line)
    }
}

/// When a job runs.
#[derive(Debug, Clone)]
pub enum Timing {
    /// Cron, on the clock of the machine.
    Cron(Cron),
    /// A crontab with `CRON_TZ` in cronie, and the zone of the machine.
    CronElsewhere(Cron, Rc<Zone>),
    Systemd(Expression, Clock),
    Kubernetes(Cron),
    GitHub(Cron),
    /// Not at a time that can be told beforehand.
    Unforeseen(String),
}

impl Timing {
    /// The five fields, where the schedule has them.
    pub fn cron(&self) -> Option<&Cron> {
        match self {
            Self::Cron(cron)
            | Self::CronElsewhere(cron, _)
            | Self::Kubernetes(cron)
            | Self::GitHub(cron) => Some(cron),
            Self::Systemd(..) | Self::Unforeseen(_) => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Job {
    pub place: Place,
    pub name: Option<String>,
    pub system: System,
    pub expression: String,
    pub zone: Rc<Zone>,
    pub timing: Timing,
    /// The longest random delay that the system adds, in seconds.
    pub delay: u64,
    /// Why it does not run although its schedule is right.
    pub idle: Option<String>,
    /// The warnings that a comment in the file permits.
    pub allowed: Vec<Code>,
}

impl Job {
    /// The runs later than `after`, in microseconds since 1970 in UTC, as if
    /// the job was not idle.
    pub fn runs(&self, after: i64) -> Box<dyn Iterator<Item = Run>> {
        let zone = Rc::clone(&self.zone);
        match self.timing.clone() {
            Timing::Cron(cron) => Box::new(vixie::runs(cron, zone, after)),
            Timing::CronElsewhere(cron, machine) => {
                Box::new(vixie::runs_elsewhere(cron, zone, &machine, after))
            }
            Timing::Systemd(expression, clock) => {
                Box::new(systemd::runs(expression, &clock, after))
            }
            Timing::Kubernetes(cron) => Box::new(kubernetes::Runs::new(cron, zone, after)),
            Timing::GitHub(cron) => Box::new(github::runs(cron, zone, after)),
            Timing::Unforeseen(_) => Box::new(std::iter::empty()),
        }
    }
}

/// Reads an expression with the rules of one system, on a machine or in a
/// field of a file that has this time zone. Answers the zone that it runs in.
pub fn read(
    system: System,
    text: &str,
    zone: &Rc<Zone>,
    zones: &Zones,
) -> Result<(Timing, Rc<Zone>), Refused> {
    let timing = match system {
        System::Debian => read_cron(Flavour::Debian, text)?,
        System::Cronie => read_cron(Flavour::Cronie, text)?,
        System::Systemd => {
            let (expression, clock) = systemd::read(text, zone, zones)?;
            let (Clock::Zone(zone) | Clock::Season { zone, .. }) = &clock;
            let zone = Rc::clone(zone);
            return Ok((Timing::Systemd(expression, clock), zone));
        }
        System::Kubernetes => match kubernetes::read(text)? {
            kubernetes::Schedule::Cron(cron) => Timing::Kubernetes(*cron),
            kubernetes::Schedule::Every(duration) => {
                Timing::Unforeseen(format!("{duration} after the run before"))
            }
        },
        System::GitHub => Timing::GitHub(github::read(text)?),
    };
    Ok((timing, Rc::clone(zone)))
}

fn read_cron(flavour: Flavour, text: &str) -> Result<Timing, Refused> {
    if text == "@reboot" {
        return Ok(Timing::Unforeseen("at boot".to_owned()));
    }
    let cron = vixie::read(flavour, text)?;
    let random = [
        &cron.minute,
        &cron.hour,
        &cron.day,
        &cron.month,
        &cron.weekday,
    ]
    .iter()
    .any(|field| field.random);
    Ok(if random {
        Timing::Unforeseen("at a time that cronie picks when it reads the file".to_owned())
    } else {
        Timing::Cron(cron)
    })
}
