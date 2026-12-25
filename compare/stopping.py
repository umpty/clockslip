"""Asks systemd which timers cannot find a run in the years ahead. Each case is a
schedule with a step that has no end, and the answer is the run after which the
search fails, the start when it fails at once, or nothing.
"""

import datetime
import random
import re
import subprocess
import sys

# Five years.
AHEAD = 5 * 366 * 86400
ZONES = [
    "Africa/Cairo", "America/New_York", "America/Santiago", "Asia/Beirut",
    "Australia/Lord_Howe", "Australia/Sydney", "Europe/Berlin", "Europe/London",
]


def part(low: int, high: int, open_part: float, few: bool = False) -> str:
    """A part of a schedule, often with a step."""
    if random.random() < open_part:
        return "*"
    start = random.randint(low, min(high, low + 8))
    if few or random.random() < 0.25:
        return str(start)
    step = random.randint(1, high - start)
    end = f"..{high}" if random.random() < 0.1 else ""
    return f"{start}{end}/{step}"


def schedule() -> str:
    """A schedule that runs a few times a day at most."""
    weekday = random.choice(["", "", "", "", "Mon ", "Sat ", "Mon..Fri "])
    date = ""
    if random.random() < 0.7:
        month, day = part(1, 12, 0.4), part(1, 31, 0.4)
        date = f"*-{month}-{day} "
    minute = part(0, 59, 0, few=random.random() < 0.9)
    return f"{weekday}{date}{part(0, 23, 0, few=random.random() < 0.6)}:{minute}"


def ask(zone: str, start: int, text: str, count: int) -> tuple[bool, list[str]]:
    """Whether systemd finds this many runs, and what it finds. When it fails it
    prints none of them.
    """
    command = ["systemd-analyze", "calendar", f"--base-time=@{start}", f"--iterations={count}"]
    result = subprocess.run(
        [*command, text], env={"TZ": zone, "PATH": "/usr/bin"}, capture_output=True, text=True,
        check=False,
    )
    found = re.findall(r"\(in UTC\): \S+ (\S+ \S+) UTC", result.stdout)
    return "Infinite loop" not in result.stdout + result.stderr, found


def instant(found: str) -> int:
    """The seconds since 1970 of a run."""
    time = datetime.datetime.strptime(found, "%Y-%m-%d %H:%M:%S")
    return int(time.replace(tzinfo=datetime.timezone.utc).timestamp())


def failure(zone: str, start: int, text: str) -> str:
    """The run after which systemd gives up in the years ahead."""
    good, bad = 0, 2000
    while True:
        fine, found = ask(zone, start, text, bad)
        if not fine:
            break
        if len(found) < bad or instant(found[-1]) > start + AHEAD:
            return ""
        good, bad = bad, bad * 4
    last = instant(ask(zone, start, text, good)[1][-1]) if good else start
    while bad - good > 1:
        middle = (good + bad) // 2
        fine, found = ask(zone, start, text, middle)
        if fine:
            good, last = middle, instant(found[-1])
        else:
            bad = middle
    return str(last)


def main() -> None:
    """Writes a number of cases with their answers."""
    count, seed = int(sys.argv[1]), int(sys.argv[2])
    random.seed(seed)
    for _ in range(count):
        zone, text = random.choice(ZONES), schedule()
        start = 1798761600 + 60 * random.randint(0, 366 * 24 * 60)
        print(f"{zone}\t{start}\t{text}\t{failure(zone, start, text)}", flush=True)


main()
