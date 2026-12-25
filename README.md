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
.github/workflows/nightly.yml:4: github-delay: 0 3 * * *: GitHub is busiest at the start of an hour, and delays or drops runs then. Take another minute
deploy/report.yaml:6: dst-repeated: 30 1 * * *: 01:30 on 2027-11-07 comes twice in America/New_York, and Kubernetes runs it both times
deploy/sync.timer:2: dst-skipped: *:0/30: 02:00 and later on 2027-10-31 comes twice in Europe/Berlin, and systemd runs nothing the second time, so the pause is longer there
etc/cron.d/jobs:2: day-or: 0 9 1-7 * 1: Debian's cron runs it on every day that matches one of the two day fields, not both
clockslip: 5 schedules, 4 findings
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

`clockslip check` exits with 0 when it finds nothing, 1 when it finds something and 3 when it could not read a file. `--json` writes one object per finding. A comment on the line or right above it permits a finding, and `--allow` permits kinds everywhere:

```yaml
    # clockslip: allow github-delay
    - cron: '0 3 * * *'
```

`clockslip help check` lists all kinds, among them `never`, `invalid`, `timer-stops`, `uneven-step`, `short-month`, `zone-ignored` and `same-minute`. Changes of the clock are looked at five years ahead.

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

In both crons a day field that starts with `*`, such as `*/2`, makes that both have to match.

This comes from the programs, not from their manuals. Random schedules, most of them around changes of the clock in 14 time zones, were given to clockslip and to the real thing: the main loop of Debian's cron 3.0pl1-197 and of cronie 1.8.0 on a simulated clock, `systemd-analyze calendar` of systemd 263, and the cron package of Kubernetes. In the last comparison, of 16,000 schedules for each of the first three and 40,000 for Kubernetes, every run and every refusal was the same. [CONTRIBUTING.md](CONTRIBUTING.md#comparison) tells how to repeat it, and which cases are known to differ. GitHub does not publish its scheduler, so there clockslip follows the documentation.

What is accepted was compared too. Of 32,000 random crontabs for each cron, with carriage returns, zero bytes, open quotes and lines of every length, clockslip read exactly the lines that cron read. Of 24,000 random timer units it refused exactly those that systemd 263 refuses, and named every line that systemd ignores. Debian's cron drops a whole file for one mistake, cronie only the line, and systemd a timer with no valid time left, such as one with `OnCalender=daily`.

### Speed

Checking 10,000 different schedules that run often takes 0.7 seconds of processor time and 20 MB, on an Apple M4 Max. A single schedule takes a few milliseconds.

## Development

```sh
make check
```

See [CONTRIBUTING.md](CONTRIBUTING.md). `cargo bench` measures the budgets in [docs/brief.md](docs/brief.md).

## License

[MIT](LICENSE)
