"""Asks cron for the answers: writes each case as a file in /etc/cron.d, runs the
main loop of cron over a year, and prints the cases with the runs in their window.
"""

import collections
import os
import pathlib
import shutil
import subprocess
import sys

YEAR = (1798761600, 1830297600)
DAY = 86400
FOLDER = pathlib.Path("/etc/cron.d")
BATCH = 700


def answers(zone: str, start: int, end: int, cases: list[tuple[int, list[str]]]) -> dict[int, str]:
    """Runs cron once for cases in the same zone at the same time."""
    shutil.rmtree(FOLDER, ignore_errors=True)
    FOLDER.mkdir(parents=True)
    for number, (_, _, own, _, _, _, text) in cases:
        setting = "" if own == "-" else f"CRON_TZ={own}\n"
        (FOLDER / f"case{number}").write_text(f"{setting}{text} root x\n")
    result = subprocess.run(
        ["/cron", str(start), str(end + 120)],
        env={"TZ": zone},
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        text=True,
        check=True,
    )
    runs = collections.defaultdict(list)
    bad = set()
    for line in result.stdout.splitlines():
        kind, name, *at = line.split()
        number = int(name.rpartition("case")[2])
        if kind == "bad":
            bad.add(number)
        else:
            runs[number].append(int(at[0]))
    found = {}
    for number, (_, _, _, first, last, most, _) in cases:
        own = [at for at in runs[number] if int(first) < at <= int(last)]
        found[number] = "invalid" if number in bad else " ".join(map(str, own[: int(most)]))
    return found


def main() -> None:
    """Reads the cases from standard input."""
    groups = collections.defaultdict(list)
    lines = [line.rstrip("\n") for line in sys.stdin]
    for number, line in enumerate(lines):
        zone, _, first, last, *_ = fields = line.split("\t")
        time = (int(first), int(last)) if int(last) - int(first) < DAY else YEAR
        groups[zone, *time].append((number, [str(number), *fields]))
    found = {}
    for key, cases in groups.items():
        for start in range(0, len(cases), BATCH):
            found |= answers(*key, cases[start : start + BATCH])
    for number, line in enumerate(lines):
        print(f"{line}\t{found[number]}")


os.umask(0o022)
main()
