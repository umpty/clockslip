# Brief

| Field | Value |
|---|---|
| Size | tool |
| Blueprint | [cli.md](https://github.com/umpty/handbook/blob/main/blueprints/cli.md) |
| Stack | rust |
| Owner | ssl |

## Problem

The same five fields run at different times on different systems. `30 2 * * *` on the day the clock jumps forward runs at 03:00 under cron and GitHub, and not at all under Kubernetes. `*/30 2 * * *` does not run under cron either. `*:0/30` in a systemd timer pauses for an hour in autumn. `0 9 1-7 * 1` is not the first Monday. The mistake shows once or twice a year, at night, as a backup that is missing or an invoice that was sent twice. The tools that explain a schedule apply one rule to all systems, and that rule is wrong for most of them.

## Users

People who keep schedules in files: administrators of Linux servers, developers with workflows and manifests in a repository. They know the five fields and forget the exceptions.

## Prior art

All of them were run in a container, on a crontab with ten awkward lines, a workflow and a file with two CronJobs.

| Tool | Used or read | Gets right | Gets wrong | We take |
|---|---|---|---|---|
| crontab-lint 0.1 | Used | The most precise about syntax. Knows POSIX, Debian, cronie and BusyBox and their refusals, ignored `CRON_TZ`, ranges that match nothing | Shows no runs, says nothing about daylight saving time, reads crontabs only | Separate rules for each cron |
| cronview | Used | Shows next runs with notes on daylight saving time, checks whole files, finds jobs at the same minute, a single binary | One invented rule for daylight saving time. It says that cron skips 02:30, which Debian's cron and cronie run at 03:00, and that `*/15 1 * * *` runs once in autumn, where both run it twice. Refuses `~`. Reads crontabs only | The list of runs with notes, the check for the same minute |
| cronsense, the web page | Read | The quoted limits of GitHub | GitHub only, no command line, no daylight saving time | The limits, from the documentation itself |
| `systemd-analyze calendar` | Used | The truth for systemd | One expression at a time, needs systemd, warns about nothing | It is what our runs are compared with |
| gudif 0.3 | Used | Names the right traps in its README | The program is empty: it answers 0 to every file | Nothing |

crontab.guru was not used: it is a web page for one expression and shows no time zone.

## What makes this one worth using

1. The runs are those of the system that will run the job, shown by comparing tens of thousands of random schedules with the real programs. No other tool was found that does this.
2. One command reads crontabs, timers, CronJobs and workflows, so that it can guard a repository.

## Stack

Rust: it ships as one binary to people without a toolchain, reads untrusted text and has to start instantly ([stack.md](https://github.com/umpty/handbook/blob/main/stack.md), step 3). Go was ruled out because its time package hides the changes of a time zone, which are what this is about.

## Scope

- `clockslip next` lists the next runs of schedules in files, on standard input or on the command line.
- `clockslip check` reports what is surprising, with exit codes and JSON.
- Debian's cron, cronie, systemd timers, CronJobs of Kubernetes, workflows of GitHub Actions.

## Non goals

- Other notations: Quartz, AWS, BusyBox, the BSDs, launchd, Jenkins, GitLab.
- Explaining a schedule in words, converting one notation into another, editing files.
- The commands of the jobs: whether they exist, their environment, their output. The commands are not shown either, because they can hold passwords.
- Whether a job did run, is enabled, or has a file with the right owner. Whether the user of a job exists.
- Merging a timer with the files that change it. Each file is read by itself.
- Suggesting better times.

## Updates

One command installs and updates it, with the umpty installer or Homebrew. Nothing is stored between runs, so there is nothing to migrate.

## Budgets

On the reference machine, an Apple M4 Max. `cargo bench` runs the measurements.

| Budget | Target | Measured by |
|---|---|---|
| Start, 99th percentile of 200 runs of `--version` | under 50 ms | `benches/budgets.rs` |
| `check` on 10,000 different schedules | under 1 s | `benches/budgets.rs` |
| Resident memory of the same | under 100 MB | by hand, 20 MB |

## Entry points

| Input | Defended against |
|---|---|
| Arguments | Parsed into types before anything is read. Times outside 2000 to 2099 and more than 10,000 runs are refused |
| Directories | `.git` and `node_modules` are not entered. Links are followed to regular files in `cron.d`, as cron does, which can lead out of the directory. Of other links only the names are shown. Devices, pipes and sockets are not opened, except those below `/dev` and `/proc` that are named |
| Files and standard input | At most 8 MiB each, and 100,000 schedules in one run. Any bytes |
| YAML | At most 100 levels deep. An alias points to a node and is never copied, so a file cannot unfold into a larger one. Aliases that stand for more than a million entries are refused |
| Schedules | Numbers are bounded before they are used. The work for one is bounded by the minutes looked at, also for a timer with a run in each microsecond |
| Text from files in the output | Control characters and characters that change the direction of text are escaped, exact in JSON |
| Time zone names | Looked up in the list of the database, never used as a path |

Nothing is written, and nothing is sent.

## Choices

- **Debian's rules by default.** What a crontab is for cannot be seen in it. Guessing from the machine would give another answer in CI than on the server. So the default is the most common one, and `--cron cronie` is the other.
- **UTC for a CronJob without a time zone.** Kubernetes takes the zone of its controller manager, which is UTC in nearly every cluster. `--timezone` changes it.
- **The time zone database of the machine**, and the one in the program for names that the machine does not have, as all of them on Windows and old ones on Debian 13. Rules change several times a year, and the packages of the system follow sooner than a release of this program.
- **Advice does not fail the check.** 16 public repositories with scheduled workflows were tried, and most findings were about the start of the hour. A check that always fails is turned off. So a kind is advice when the schedule does what it says and only could be better, and everything else fails. There are no other levels, and `--strict` makes both the same. What is meant is permitted by name, in the file, next to the schedule.
- **What is left out is named and does not fail the check.** A template cannot be read before it is filled in, and a repository with a chart has many. The same file fails when it is named, because then it was meant.
- **A job that cron makes up for is not a finding.** `30 2 * * *` runs at 03:00 once a year. That is what most people want.
- **GitHub is followed from its documentation.** It says that a run in the hour that is left out comes after it, and nothing about the hour that comes twice. `check` says that this is not documented, and `next` shows one run.
- **systemd 263 and cronie 1.8** where versions differ, except where an older one would lose a run in silence. [CONTRIBUTING.md](../CONTRIBUTING.md#comparison) lists the differences.

## Deviations

- **`next` exits 1 when a schedule is refused** or a file cannot be read, after it has listed the rest. The list would be incomplete without a word otherwise.

## Done

- `compare/run` finds no difference for 8,000 schedules of each system, with a new seed.
- Every kind of finding, option, exit code and JSON field is documented and tested.
- Arbitrary text at every entry point ends with an answer, in bounded time.
- The README is true, from a clean container.
