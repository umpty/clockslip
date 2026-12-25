<img src=".github/logo.svg" width="72" height="72" alt="">

# clockslip

Shows when cron jobs, systemd timers, Kubernetes CronJobs and GitHub workflows really run next, and warns about the runs that surprise.

Not released yet.

## Install and update

Linux and macOS:

```sh
curl -fsSL https://raw.githubusercontent.com/umpty/install/main/install.sh | sh -s -- clockslip
```

Windows:

```powershell
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/umpty/install/main/install.ps1))) -Name clockslip
```

Run the same command again to update. With Homebrew: `brew install umpty/tap/clockslip` and `brew upgrade`.

## Usage

```sh
clockslip next
```

```
Sat 2026-12-26 00:30 +01:00  Europe/Berlin     in 30 minutes  *:0/30       deploy/sync.timer:2
Sat 2026-12-26 02:30 +01:00  Europe/Berlin     in 2 hours     30 2 * * *   etc/cron.d/jobs:1
Sat 2026-12-26 03:00 +00:00  UTC               in 4 hours     0 3 * * *    .github/workflows/nightly.yml:4  Nightly
Sat 2026-12-26 01:30 -05:00  America/New_York  in 7 hours     30 1 * * *   deploy/report.yaml:6  report
Mon 2026-12-28 09:00 +01:00  Europe/Berlin     in 2 days      0 9 1-7 * 1  etc/cron.d/jobs:2
```

It searches the current directory for crontabs, files in `cron.d`, systemd timers, `CronJob` manifests of Kubernetes and workflows of GitHub Actions. To hear what is surprising about them:

```sh
clockslip check --timezone Europe/Berlin
```

```
.github/workflows/nightly.yml:4: github-delay (advice): 0 3 * * *: GitHub is busiest at the start of an hour, and delays or drops runs then. Take another minute
deploy/report.yaml:6: dst-repeated: 30 1 * * *: 01:30 on 2027-11-07 comes twice in America/New_York, and Kubernetes runs it both times
deploy/sync.timer:2: dst-skipped: *:0/30: 02:00 and later on 2027-10-31 comes twice in Europe/Berlin, and systemd runs nothing the second time, so the pause is longer there
etc/cron.d/jobs:2: day-or: 0 9 1-7 * 1: Debian's cron runs it on every day that matches one of the two day fields, not both
clockslip: 5 schedules, 4 findings, 1 of them advice
```

More examples:

```sh
clockslip next /etc/crontab /etc/cron.d /usr/lib/systemd/system
crontab -l | clockslip next -
clockslip next -e '30 2 * * *' --timezone America/New_York --from 2027-03-13
clockslip next -e 'Mon *-*-* 02:30' --system systemd --count 10
```

Say `--cron cronie` for a machine with Fedora, Red Hat, SUSE or Arch. Without it a crontab is read the way Debian and Ubuntu do. `--timezone` is the time zone of the machine that will run the crontabs and timers, by default that of yours.

### In CI

A crontab or a timer does not say in which time zone its server is, and the machine of a CI job is in UTC, where the clock never changes. So name the zone, or every finding about daylight saving time is missing:

```sh
clockslip check --timezone Europe/Berlin
```

Without it the last line of the output names the zone that was assumed. CronJobs and workflows without a zone are in UTC on every machine.

| Exit code | |
|---|---|
| 0 | Nothing was found, or only advice |
| 1 | Something is wrong: a schedule is refused, never runs, or runs at another time or more or less often than it seems to |
| 2 | Wrong usage |
| 3 | A file could not be read |

Advice is marked as such and does not fail the check: `github-delay`, `same-minute`, `uneven-step` and `day-and`. With `--strict` it does.

What a search of a directory leaves out is always named on standard error, also with `--quiet`: templates with `{{`, such as those of a Helm chart, CronJobs without a schedule, such as the patches of Kustomize, and links that lead out of the directory. They do not change the exit code, so that a repository with charts can be checked. With `--strict` the exit code is then 3. To check a chart, check what it renders to:

```sh
helm template chart | clockslip check -
```

`--json` writes one object per finding. A comment on the line or right above it permits a finding, and `--allow` permits kinds everywhere:

```yaml
    # clockslip: allow short-month
    - cron: '17 3 31 * *'
```

`clockslip help check` lists all kinds, among them `never`, `invalid`, `timer-stops`, `short-month`, `old-version` and `dst-skipped`. Changes of the clock are looked at five years ahead.

### What each system does

A clock that jumps leaves out local times in spring and repeats some in autumn. Every system deals with that in its own way:

| | A time that is left out | A time that comes twice | Both day fields set |
|---|---|---|---|
| Debian's cron and cronie, fixed time such as `30 2 * * *` | runs right after the jump | runs once | either is enough |
| The same, when the minute or the hour starts with `*` | is lost | runs twice | either is enough |
| cronie with a `CRON_TZ` other than that of the machine | is lost | runs twice | either is enough |
| systemd | is lost | runs once, also `*:0/30`, which then pauses for an hour | both have to match |
| Kubernetes | is lost | runs twice | either is enough |
| GitHub | runs right after the jump | not documented | either is enough |

Versions of systemd from before December 2026, which are in Debian 13 and Ubuntu 24.04, also stop a timer such as `0/7:00` or `*-1/5-1 02:30` when the clock goes forward, and it does not start again by itself. `check` reports it as `timer-stops`. The same timers written as `0..23/7:00` and `*-1..12/5-1 02:30` run on.

When cron makes up for times that are left out, it waits 10 seconds after each missed minute that had a job. So 30 jobs at 30 different minutes start over the first five minutes after the jump. clockslip shows all of them at the minute of the jump, and the comparison below does not see the difference.

In both crons a day field that starts with `*`, such as `*/2`, makes that both have to match.

This comes from the programs, not from their manuals. Random schedules, most of them around changes of the clock in 14 time zones, were given to clockslip and to the real thing: the main loop of Debian's cron 3.0pl1-197 and of cronie 1.8.0 on a simulated clock, `systemd-analyze calendar` of systemd 263, and the cron package of Kubernetes. In the last comparison, of 16,000 schedules for each of the first three and 40,000 for Kubernetes, every run and every refusal was the same.

What is accepted was compared too, with random files. In the last comparison there was no difference:

| Files | Compared with |
|---|---|
| 32,000 crontabs for each cron | The lines that Debian's cron and cronie read |
| 24,000 timers | The settings that `systemd-analyze verify` ignores, and the timers that it refuses |
| 40,000 CronJobs | What the API server of Kubernetes 1.38 refuses |
| 40,000 workflows | The mistakes that the parser in GitHub's language server finds |

[CONTRIBUTING.md](CONTRIBUTING.md#comparison) tells how to repeat it, which cases are known to differ, and what is not looked at. GitHub does not publish its scheduler, so there clockslip follows the documentation.

### What it does not see

Cron looks up the user of each line in `/etc/crontab` and `/etc/cron.d`, and clockslip cannot: the server may be another machine. It reports what cannot be a user, such as a number or a day of the week, and well known commands such as `php` or `curl`, which stand there when the user was forgotten. Any other name is taken as it is. When there is no such user, cronie does not run the job, and Debian's cron ignores the whole file.

### Speed

Checking 10,000 different schedules that run often takes 0.7 seconds of processor time and 20 MB, on an Apple M4 Max. A single schedule takes a few milliseconds.

## Development

```sh
make check
```

See [CONTRIBUTING.md](CONTRIBUTING.md). `cargo bench` measures the budgets in [docs/brief.md](docs/brief.md).

## License

[MIT](LICENSE)
