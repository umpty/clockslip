# Contributing

This project follows the [umpty handbook](https://github.com/umpty/handbook). Read `process.md` there before the first change.

```sh
make check
```

runs the lint, tests and audit of CI. `make fmt` formats. A change is ready when `make check` passes.

## Requirements

- Rust through [rustup](https://rustup.rs); the toolchain is pinned in `rust-toolchain.toml`
- make
- `make setup` installs the remaining tools

## Comparison

`tests/answers` holds what the real programs answered to 600 random schedules or files each. The tests compare every run, and every line that is read, with them. To ask the programs again, about others, with Docker:

```sh
compare/run systemd 8000 5
```

The arguments are the comparison, the number of cases, and a seed. `compare/run --record` writes `tests/answers` again.

| Comparison | What is compared |
|---|---|
| `debian`, `cronie`, `systemd`, `kubernetes` | The runs of random schedules, most of them around changes of the clock |
| `debian-crontabs`, `cronie-crontabs` | The lines of random crontabs that cron reads |
| `systemd-timers` | The lines of random timer units that systemd ignores, and the units that it refuses |
| `manifests` | The CronJobs that the API server of Kubernetes refuses |
| `workflows` | The workflows in which the parser of GitHub's language server finds mistakes |
| `old-systemd` | Which timers systemd 257 ends, and after which run |

- For cron, `compare/cron.c` is linked with the object files of the real source, except the one that starts processes. It gives the main loop a clock of its own and prints the jobs that the loop starts.
- For systemd it is `systemd-analyze calendar` and `systemd-analyze verify`, and for Kubernetes the version of `robfig/cron` that Kubernetes uses. For manifests it is `kube-apiserver` with etcd and nothing else.
- For workflows it is `@actions/workflow-parser`, which does not know the names of time zones.

Known to differ, and left out by `examples/cases.rs`:

- cronie before 1.8 refuses a range such as `fri-sun`, and 1.7.0 to 1.7.2 accept it and never run it, like any other range that runs backwards. Red Hat has fixed the first in its 1.5.7 and 1.7.0. clockslip shows the runs of version 1.8, and `check` reports the range.
- cronie does not notice when a place moves its clock without daylight saving time, as Samoa did in 2011, until it is started again. clockslip shows the runs after that.
- Debian's cron on ARM does not see some mistakes, because `char` has no sign there. The job then never runs. clockslip reports the mistake, as cron does on x86-64.
- systemd, days counted from the end of the month (`~`) on the very day of a change of the clock. The answer then depends on what the C library was asked before.
- systemd, seconds in Pacific/Chatham, where the clock jumps from 02:45 to 03:45.
- systemd, an abbreviation such as `CEST` as time zone. After the last change of the clock systemd can run the timer once more before it stops.
- systemd before 263, 262.3, 261.6, 260.8 and 259.12, all of December 2026, carries a step over the end of a month, day or hour wrongly. It loses the first run after midnight for `*:0/7`, and it cannot work out the next run of `0/7:00` in the night before the clock goes forward. clockslip shows the runs of version 263, and `check` reports both. `src/systemd/old.rs` follows the search of version 257.13. That the timer then ends is read from the source of the manager. Version 255 of Ubuntu 24.04 differs a little for steps of days that go on over the end of a year, and Antarctica/Troll, which moves its clock by two hours, is left out of the comparison.

- Jobs that cron makes up for after a jump. It waits 10 seconds after each missed minute that had a job. The simulated clock stands still meanwhile, so the comparison does not see it.

Not looked at, because a file does not show it:

- Whether the user in a system crontab exists. Debian's cron drops the whole file when one does not. `src/user.rs` holds what is reported: names that no user can have, and commands that hardly any user is called after.
- The owner and the mode of a crontab.
- Whether a service with the name of the timer exists.
- The other fields of a CronJob, such as its `jobTemplate`, and the other parts of a workflow.
- The other sections of a timer, except settings there that belong in `[Timer]`.
