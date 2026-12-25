//! What cannot be the name of a user in a crontab of the system.

use crate::cron::Unit;

/// Commands that are often written where the user is missing. Left out are the
/// ones that are also the name of a common account, such as `mail`, `backup`,
/// `git`, `node`, `mysql` or `sync`.
const COMMANDS: [&str; 118] = [
    ".",
    "apt",
    "apt-get",
    "aptitude",
    "ash",
    "awk",
    "aws",
    "bash",
    "bunzip2",
    "bzip2",
    "case",
    "cat",
    "cd",
    "certbot",
    "chmod",
    "chown",
    "chronic",
    "composer",
    "cp",
    "crontab",
    "csh",
    "curl",
    "dash",
    "date",
    "dd",
    "df",
    "dnf",
    "docker",
    "docker-compose",
    "drush",
    "du",
    "echo",
    "env",
    "eval",
    "exec",
    "exit",
    "export",
    "false",
    "find",
    "fish",
    "flock",
    "for",
    "freshclam",
    "fstrim",
    "gcloud",
    "grep",
    "gunzip",
    "gzip",
    "if",
    "ionice",
    "java",
    "journalctl",
    "kill",
    "killall",
    "ksh",
    "kubectl",
    "ln",
    "logger",
    "logrotate",
    "ls",
    "make",
    "mkdir",
    "mongodump",
    "mount",
    "mv",
    "mysqlcheck",
    "mysqldump",
    "nice",
    "nohup",
    "npm",
    "npx",
    "ntpdate",
    "perl",
    "pg_dump",
    "pg_dumpall",
    "php",
    "pip",
    "pkill",
    "podman",
    "poweroff",
    "printf",
    "psql",
    "python",
    "rclone",
    "reboot",
    "redis-cli",
    "rm",
    "rmdir",
    "rsync",
    "ruby",
    "run-parts",
    "runuser",
    "s3cmd",
    "scp",
    "sed",
    "sendmail",
    "service",
    "set",
    "sh",
    "sleep",
    "source",
    "sqlite3",
    "ssh",
    "sudo",
    "systemctl",
    "tar",
    "test",
    "timeout",
    "touch",
    "true",
    "umount",
    "unzip",
    "updatedb",
    "vacuumdb",
    "wget",
    "while",
    "zip",
    "zsh",
];
/// Commands that are installed with their version in the name.
const VERSIONED: [&str; 5] = ["perl", "php", "pip", "python", "ruby"];
const SCRIPTS: [&str; 6] = [".bash", ".php", ".pl", ".py", ".rb", ".sh"];

/// Why no user can have this name. Cron looks it up and does not start the job
/// when there is no such user.
pub fn mistake(name: &str) -> Option<String> {
    let is_wrong = |c: char| c.is_ascii_control() || "/:;,*?!#%&|=<>()[]{}\"'`".contains(c);
    if is_time(name) {
        return Some(format!(
            "{name} stands where the name of a user belongs. Cron has five fields, and none for \
             seconds"
        ));
    }
    (name.starts_with(['-', '$', '~']) || name.contains(is_wrong))
        .then(|| format!("{name:?} stands where the name of a user belongs"))
}

/// Whether the name is a value of the day of the week or a number, or a range
/// of them.
pub fn is_time(name: &str) -> bool {
    let is_value = |text: &str| {
        !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
            || Unit::DayOfWeek.named(text).is_some()
    };
    name.splitn(2, '-').all(is_value)
}

/// Whether the name is a command that hardly any user is called after.
pub fn is_command(name: &str) -> bool {
    let base = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    COMMANDS.contains(&name)
        || VERSIONED.contains(&base)
        || SCRIPTS.iter().any(|end| name.ends_with(end))
}
