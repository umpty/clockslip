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
clockslip
```

## Development

```sh
make check
```

See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE)
