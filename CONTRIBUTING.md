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

`tests/answers` holds what the real programs answered to 600 random schedules each. The tests compare every run with them. To ask the programs again, about other schedules, with Docker:

```sh
compare/run systemd 8000 5
```

The arguments are `debian`, `cronie`, `systemd` or `kubernetes`, the number of schedules, and a seed. `compare/run --record` writes `tests/answers` again.

- For cron, `compare/cron.c` is linked with the object files of the real source, except the one that starts processes. It gives the main loop a clock of its own and prints the jobs that the loop starts.
- For systemd it is `systemd-analyze calendar`, and for Kubernetes the version of `robfig/cron` that Kubernetes uses.

Known to differ, and left out by `examples/cases.rs`:

- cronie before 1.8 reads a range such as `fri-sun` or `5-0` as nothing, and 1.8 as Friday to Sunday. clockslip refuses it. Versions 1.7.0 to 1.7.2 also accept any other range that runs backwards, and match nothing.
- cronie does not notice when a place moves its clock without daylight saving time, as Samoa did in 2011, until it is started again. clockslip shows the runs after that.
- Debian's cron on ARM does not see some mistakes, because `char` has no sign there. The job then never runs. clockslip reports the mistake, as cron does on x86-64.
- systemd, days counted from the end of the month (`~`) on the very day of a change of the clock. The answer then depends on what the C library was asked before.
- systemd, seconds in Pacific/Chatham, where the clock jumps from 02:45 to 03:45.
- systemd, an abbreviation such as `CEST` as time zone. After the last change of the clock systemd can run the timer once more before it stops.
- systemd before version 263 loses the first run after midnight for steps such as `*:0/7`. clockslip shows the runs of version 263, and `uneven-step` mentions it.
