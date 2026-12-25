"""Asks systemd for the answers, with systemd-analyze calendar."""

import collections
import datetime
import subprocess
import sys



def moment(text: str) -> int:
    """Reads a time such as 'Sun 2027-10-31 01:00:00 UTC'."""
    time = datetime.datetime.strptime(" ".join(text.split()[1:3]), "%Y-%m-%d %H:%M:%S")
    return int(time.replace(tzinfo=datetime.timezone.utc).timestamp())


def ask(zone: str, base: str, most: str, texts: list[str]) -> str:
    """Runs systemd-analyze for schedules with the same start."""
    command = ["systemd-analyze", "calendar", f"--base-time=@{base}", f"--iterations={most}"]
    environment = {"TZ": zone, "LC_ALL": "C.UTF-8", "PATH": "/usr/bin"}
    result = subprocess.run(
        [*command, "--", *texts], env=environment, capture_output=True, text=True, check=False
    )
    return result.stdout


def runs(output: str) -> list[int]:
    """The times in the output for one schedule."""
    times = []
    lines = [line.strip() for line in output.splitlines()]
    for line, after in zip(lines, [*lines[1:], ""]):
        if line.startswith(("Next elapse:", "Iteration #")) and "never" not in line:
            text = after.removeprefix("(in UTC):") if after.startswith("(in UTC)") else line
            times.append(moment(text.partition(": ")[2] if text is line else text))
    return times


def main() -> None:
    """Reads the cases from standard input."""
    lines = [line.rstrip("\n") for line in sys.stdin]
    groups = collections.defaultdict(list)
    for number, line in enumerate(lines):
        zone, own, first, last, most, text = line.split("\t")
        text = text if own == "-" else f"{text} {own}"
        groups[zone, first, most].append((number, int(last), int(most), text))
    found = {}
    for (zone, first, most), cases in groups.items():
        for number, last, limit, text in cases:
            output = ask(zone, first, most, [text])
            times = [at for at in runs(output) if at <= last]
            valid = "Normalized form:" in output
            found[number] = " ".join(map(str, times[:limit])) if valid else "invalid"
    for number, line in enumerate(lines):
        print(f"{line}\t{found[number]}")


main()
