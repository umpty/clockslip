"""Asks cron which lines of random crontabs it reads. Each case is a file, for a
user or for the system, and the answer is the numbers of the lines that became an
entry.
"""

import os
import pathlib
import random
import re
import shutil
import subprocess
import sys

SYSTEM = pathlib.Path("/etc/cron.d")
SPOOL = pathlib.Path(os.environ["SPOOL"])
MARK = b"line"
BATCH = 500

TIMES = [
    *["0 5 * * *"] * 12, "@daily", "@reboot", "@Daily", "@every 1h", "0  5\t* * *", "0 5 * *",
    "61 5 * * *", "* * * * *", "0 5 * * mon", "0 5 * * 1-7/2", "0 0 5 * * *", "-0 5 * * *",
    "- 0 5 * * *", "0 5 */2,x * *", "5/10 * * * *", "\v0 5 * * *", "0 5 * * *\r", "0 5\r* * *",
    "00000000000000000000005 5 * * *", "0" * 200 + "5 5 * * *", "0" * 1200 + "5 5 * * *",
    "1," * 700 + "2 5 * * *", "0 5 * * fri-sun", "0 5 ? * *", "~ 5 * * *",
]
USERS = [*["root"] * 14, "root ", "root\t", "/bin/true", "root\r", "\vroot", "php", "1-5", "mon", "7", "cd"]
if SPOOL.name == "cron":
    # cronie reads a line with an unknown user, and then cannot start the job.
    USERS = USERS[:-8]
OTHERS = [
    "", "", " ", "\t ", "\r", "\f", "\v", " \r", "\xa0", "# a comment", "  # another", "#\r",
    "\r# comment", "FOO=bar", "FOO = bar", "FOO=bar\r", 'FOO="bar"\r', '"A B"="c"', "FOO=", "=x",
    "FOO", "FOO bar=x", "MAILTO=''", 'FOO="open', "FOO='a' b", "FOO=" + "x" * 1200,
    'FOO="' + "x" * 990 + '"', 'FOO="' + "x" * 991 + '"', 'FOO="' + "x" * 992 + '"',
    'FOO="' + "x" * 993 + '"', 'FOO="' + "x" * 1200 + '"', "F" * 1200 + "=x", "\ufeff",
    "[Timer]", "* * * *", "\0", "a\0b",
]
LENGTHS = [0] * 30 + [900, 997, 998, 999, 1000, 1005, 2000]
ENDINGS = ["\n"] * 12 + ["", "\r\n", "\n\n", "\n ", "\n#", "\r"]


def line(kind: str, number: int) -> bytes:
    """A line, which carries its number when it may become an entry."""
    if random.random() < 0.35:
        return random.choice(OTHERS).encode("latin-1", "replace" if number % 2 else "ignore")
    time = random.choice(TIMES)
    start = random.choice(["", "", "", " ", "\t"]) + time
    # After four fields the user would be the fifth, and the command the user.
    users = USERS if len(re.split("[ \t]+", time)) == 5 else ["root"]
    user = random.choice(users) + random.choice([" ", " ", "\t"]) if kind == "system" else ""
    command = MARK + str(number).encode() + b"." if random.random() < 0.97 else b""
    command += b"x" * max(0, random.choice(LENGTHS) - len(command))
    end = random.choice(["", "", "", " ", "\r", " %a", " \\"])
    return f"{start}{random.choice([' ', ' ', '\t'])}{user}".encode() + command + end.encode()


def crontab(kind: str) -> bytes:
    """A file of a few lines."""
    text = b""
    if random.random() < 0.01:
        text = random.choice([b"\n", b"#\n", b"A=b\n"]) * random.randint(9995, 10010)
    if kind == "user" and random.random() < 0.01:
        text = b"#" * random.randint(32750, 32775) + b"\n" + text
    first = text.count(b"\n") + 1
    count = random.choice([1, 1, 2, 3, 6])
    text += b"\n".join(line(kind, number) for number in range(first, first + count))
    return text + random.choice(ENDINGS).encode()


def ask(cases: list[tuple[str, bytes]]) -> list[list[int]]:
    """The numbers of the lines that cron reads."""
    for folder in (SYSTEM, SPOOL):
        shutil.rmtree(folder, ignore_errors=True)
        folder.mkdir(parents=True)
    for number, (kind, text) in enumerate(cases):
        path = SYSTEM / f"case{number}" if kind == "system" else SPOOL / f"case{number}"
        path.write_bytes(text)
        path.chmod(0o600)
    result = subprocess.run(["/cron"], capture_output=True, check=True)
    read: list[list[int]] = [[] for _ in cases]
    for entry in result.stdout.splitlines():
        what, file, *command = entry.split()
        if what != b"entry":
            continue
        found = bytes.fromhex(command[0].decode()) if command else b""
        name = int(file.rpartition(b"case")[2])
        if found.startswith(MARK):
            read[name].append(int(found[len(MARK) :].partition(b".")[0]))
        else:
            read[name].append(0)
    return read


def main() -> None:
    """Writes a number of cases with their answers."""
    count, seed = int(sys.argv[1]), int(sys.argv[2])
    random.seed(seed)
    with open("/etc/passwd", "a", encoding="ascii") as users:
        users.writelines(f"case{n}:x:{2000 + n}:0::/:/bin/sh\n" for n in range(BATCH))
    for start in range(0, count, BATCH):
        cases = []
        for _ in range(min(BATCH, count - start)):
            kind = random.choice(["system", "user"])
            cases.append((kind, crontab(kind)))
        for (kind, text), read in zip(cases, ask(cases)):
            numbers = " ".join(map(str, sorted(read)))
            print(f"{kind}\t{text.hex()}\t{numbers}")


main()
