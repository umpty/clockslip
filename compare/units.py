"""Asks systemd which settings of random timer units it takes. Each case is a
unit, and the answer is the numbers of the lines that it ignores in [Timer], and
whether it refuses the unit.
"""

import pathlib
import random
import re
import shutil
import subprocess
import sys

FOLDER = pathlib.Path("/units")
BATCH = 100
UNITS = [
    "s", "sec", "seconds", "min", "m", "h", "hr", "hours", "d", "days", "w", "weeks", "M", "month",
    "y", "year", "ms", "us", "\u00b5s", "", "minz", "fortnight", "H", "sek", "Min", "mins", "S",
]
KEYS = [
    *["OnCalendar"] * 8, "OnBootSec", "OnStartupSec", "OnActiveSec", "OnUnitActiveSec",
    "OnUnitInactiveSec", "RandomizedDelaySec", "AccuracySec", "OnCalender", "onCalendar",
    "Persistent", "OnClockChange", "OnTimezoneChange", "X-Own", "OnBootSecs", "Description",
    "WakeSystem", "RemainAfterElapse", "FixedRandomDelay", "RandomizedOffsetSec",
    "DeferReactivation", "Unit", "Unit",
]
TARGETS = [
    "true.service", "a.target", "true", "service", ".service", "a.services", "a b.service", "a@.x",
    "a@b.service", "@b.service", "a/b.service", "a.b.path", "x" * 248 + ".service",
    "x" * 247 + ".service", "a\\x2db.service", "sleep.service timers.target", "a.timer",
]
CALENDARS = [
    "daily", "hourly", "*:0/15", "Mon *-*-1 05:00", "05:00 UTC", "0 5 * * *", "*:*/5", "25:00",
    "soon", "2020-01-01", "*-*-* 05:00:00", "'05:00'", "05:00 # night", "@daily", "Mon,Tue 5:00",
]
SWITCHES = ["yes", "no", "true", "1", "0", "on", "off", "YES", "maybe", "2", "y", "f"]


def span() -> str:
    """A time span, or something close to it."""
    if random.random() < 0.05:
        return random.choice(["infinity", "infinity s", "", "-1", "soon", "1.5.5", "1,5h", "1:30"])
    parts = []
    for _ in range(random.choice([1, 1, 1, 2, 3])):
        number = random.choice(["5", "0", "1.5", "10", "+5", "1.", ".5", "-0", "007", "99999999999"])
        parts.append(number + random.choice(["", "", " "]) + random.choice(UNITS))
    return random.choice(["", " "]).join(parts)


def setting() -> str:
    """A line of the section."""
    if random.random() < 0.15:
        return random.choice(
            ["# a comment", "; another", "", "  ", "[Timer]", "[Unit]", "[X-Own]", "[Service]",
             "[timer]", "[Path]", " [Timer] ", "OnCalendar", "=daily", "OnCalendar=daily \\", "\\", " \\", "\\\\", "Timer]", "\t# note"]
        )
    key = random.choice(KEYS)
    if random.random() < 0.08:
        value = ""
    elif key in ("OnCalendar", "OnCalender", "onCalendar"):
        value = random.choice(CALENDARS)
    elif key.endswith(("Sec", "Secs")):
        value = span()
    elif key == "Unit":
        value = random.choice(TARGETS)
    else:
        value = random.choice(SWITCHES)
    space = random.choice(["", "", " "])
    return f"{random.choice(['', '', ' '])}{key}{space}={space}{value}"


def unit() -> str:
    """A unit with a few settings."""
    lines = [setting() for _ in range(random.choice([0, 1, 1, 2, 3, 5]))]
    if random.random() < 0.95:
        lines.insert(0, "[Timer]")
    if random.random() < 0.02:
        lines.append(random.choice(["[Timer", "[Install", "[]", "[a*]", "[a\\]", "[Timer]]", "['a']", "[ü]"]))
    text = "\n".join(lines) + random.choice(["\n", "\n", "", "\r\n"])
    if random.random() < 0.03:
        text = "\ufeff" + text
    return text


def ask(texts: list[str]) -> list[tuple[list[int], bool]]:
    """What systemd says to each unit."""
    shutil.rmtree(FOLDER, ignore_errors=True)
    FOLDER.mkdir()
    paths = []
    for number, text in enumerate(texts):
        path = FOLDER / f"case{number}.timer"
        path.write_text(text, encoding="utf-8", newline="")
        (FOLDER / f"case{number}.service").write_text("[Service]\nExecStart=/bin/true\n")
        paths.append(str(path))
    said = ""
    for path in paths:
        result = subprocess.run(
            ["systemd-analyze", "verify", "--man=no", "--recursive-errors=no", path],
            capture_output=True, text=True, check=False,
        )
        said += result.stdout + result.stderr
    ignored: list[set[int]] = [set() for _ in texts]
    refused = [False] * len(texts)
    for line in said.splitlines():
        place = re.match(r"\S*?case(\d+)\.timer:(\d+): (.*)", line)
        # Whether [Unit] has other settings is not what this is about.
        elsewhere = re.match(r"Unknown key '(\w*)' in section \[Unit\]", place[3]) if place else None
        if elsewhere and elsewhere[1] in ("OnCalender", "onCalendar", "OnBootSecs"):
            continue
        if place and "ection header" not in place[3]:
            ignored[int(place[1])].add(int(place[2]))
        name = re.search(r"case(\d+)\.timer:? (.*)", line)
        if name and re.search("Refusing|bad unit file|not loaded|Bad message", name[2]):
            refused[int(name[1])] = True
    return [(sorted(lines), bad) for lines, bad in zip(ignored, refused)]


def main() -> None:
    """Writes a number of cases with their answers."""
    count, seed = int(sys.argv[1]), int(sys.argv[2])
    random.seed(seed)
    for start in range(0, count, BATCH):
        texts = [unit() for _ in range(min(BATCH, count - start))]
        for text, (ignored, refused) in zip(texts, ask(texts)):
            numbers = " ".join(map(str, ignored))
            print(f"{text.encode().hex()}\t{numbers}\t{int(refused)}", flush=True)


main()
