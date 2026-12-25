//! What can be wrong with a schedule.

use std::rc::Rc;

use clap::ValueEnum;

use crate::job::{Job, Place, System};
use crate::zone::Zone;

/// The kinds of findings. Their names are public interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, ValueEnum, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Code {
    /// The system refuses the schedule
    Invalid,
    /// The system does not read the file, the line or a part of it
    Ignored,
    /// The line has no command to run
    NoCommand,
    /// No time comes that matches the schedule
    Never,
    /// A change of the clock makes the system skip a run
    DstSkipped,
    /// A change of the clock makes the system run it twice
    DstRepeated,
    /// A change of the clock ends a systemd timer
    TimerStops,
    /// Both day fields are set, and one of them is enough
    DayOr,
    /// Both day fields are set, and both have to match
    DayAnd,
    /// Not every month has the day
    ShortMonth,
    /// The step does not divide the hour, the day or the month
    UnevenStep,
    /// Older versions of the system lose a run or refuse it
    OldVersion,
    /// A time zone is set where the system does not look at it
    ZoneIgnored,
    /// The time zone does not exist
    ZoneUnknown,
    /// The time zone has an old name that Debian 13 may not know
    ZoneOld,
    /// GitHub runs a workflow at most every 5 minutes
    GithubInterval,
    /// GitHub delays or drops runs at the start of an hour
    GithubDelay,
    /// Kubernetes may miss runs with this startingDeadlineSeconds
    ShortDeadline,
    /// Many jobs start at the same minute
    SameMinute,
}

impl Code {
    pub fn name(self) -> &'static str {
        match self {
            Self::Invalid => "invalid",
            Self::Ignored => "ignored",
            Self::NoCommand => "no-command",
            Self::Never => "never",
            Self::DstSkipped => "dst-skipped",
            Self::DstRepeated => "dst-repeated",
            Self::TimerStops => "timer-stops",
            Self::DayOr => "day-or",
            Self::DayAnd => "day-and",
            Self::ShortMonth => "short-month",
            Self::UnevenStep => "uneven-step",
            Self::OldVersion => "old-version",
            Self::ZoneIgnored => "zone-ignored",
            Self::ZoneUnknown => "zone-unknown",
            Self::ZoneOld => "zone-old",
            Self::GithubInterval => "github-interval",
            Self::GithubDelay => "github-delay",
            Self::ShortDeadline => "short-deadline",
            Self::SameMinute => "same-minute",
        }
    }

    /// Whether the schedule does what it says, and only could be better or
    /// clearer.
    pub fn is_advice(self) -> bool {
        matches!(
            self,
            Self::DayAnd | Self::UnevenStep | Self::GithubDelay | Self::SameMinute
        )
    }

    /// Whether the schedule does not run at all because of it.
    pub fn stops(self) -> bool {
        matches!(self, Self::Invalid | Self::Ignored)
    }
}

#[derive(Debug, Clone)]
pub struct Finding {
    pub place: Place,
    pub code: Code,
    pub system: System,
    pub expression: Option<String>,
    pub message: String,
    /// The run that it is about, and the zone to show it in.
    pub at: Option<(i64, Rc<Zone>)>,
}

impl Finding {
    pub fn new(place: Place, system: System, code: Code, message: String) -> Self {
        Self {
            place,
            code,
            system,
            expression: None,
            message,
            at: None,
        }
    }

    pub fn of(job: &Job, code: Code, message: String) -> Self {
        Self {
            expression: Some(job.expression.clone()),
            ..Self::new(job.place.clone(), job.system, code, message)
        }
    }

    #[must_use]
    pub fn at(self, instant: i64, zone: &Rc<Zone>) -> Self {
        Self {
            at: Some((instant, Rc::clone(zone))),
            ..self
        }
    }
}
