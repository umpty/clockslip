"""Asks the API server of Kubernetes which random CronJobs it takes. Each case is
a manifest, and the answer is the fields that it refuses, or nothing.
"""

import json
import random
import re
import ssl
import subprocess
import sys
import time
import urllib.error
import urllib.request

ADDRESS = "https://127.0.0.1:6443"
USER = {"Authorization": "Bearer anyone"}
TIMES = [
    *["17 5 * * *"] * 10, "@daily", "@every 1h", "@every 5", "@every -1h", "@Daily", "@reboot",
    "@every", "61 5 * * *", "17 5 * *", "17 5 * * * *", "0 17 5 * * *", "17 5 * * 7", "17 5 * * 0-6",
    "17 5 ? * ?", "17 5 * * mon", "17 5 * * MON-fri", "17 5 * jan *", "*/7 5 * * *", "17 5 */2 * 1",
    "17-5 5 * * *", "17/5 5 * * *", "TZ=UTC 17 5 * * *", "CRON_TZ=UTC 17 5 * * *", "", " ", "soon",
    " 17 5 * * * ", "17\t5 * * *", "17 5 * * 1,", "17 5 * * ,1", "17 5 0 * *", "17 5 L * *",
    "17 5 * * 5#1", "17 24 * * *", "+17 5 * * *", "0017 5 * * *", "17 5 * * *,", "*/0 5 * * *",
    "17 5 30 2 *", "@every 1h TZ", "17 5 * * 1-1", "* * * * */9", "17 5 * * **",
]
ZONES = [
    *["Europe/Berlin", "Etc/UTC", "UTC"] * 4, "Europe/Amsterdm", "Local", "local", "", " UTC", "utc",
    "EST5EDT", "CET", "UTC+1", "+01:00", "europe/berlin", "GMT", "/UTC", "../UTC", "Etc/GMT+5",
    "null", "Europe", "zone.tab",
]
VERSIONS = [*["batch/v1"] * 20, "batch/v1beta1", "batch/v2", "batch/v2alpha1", "batch", "v1"]
VALID = """
  jobTemplate:
    spec:
      template:
        spec:
          restartPolicy: Never
          containers: [{name: a, image: a}]
"""


def text(value: str) -> str:
    """A string in one of the ways to write it."""
    ways = [json.dumps(value), "'" + value.replace("'", "''") + "'"]
    is_plain = value == value.strip() and value and value[0] not in "*@,%" and "\t" not in value
    if is_plain and ": " not in value and " #" not in value:
        ways.append(value)
    if value == value.strip() and value and "\t" not in value:
        ways.append(">-\n    " + value)
    return random.choice(ways)


def name() -> str:
    """The name of a job. Only the length is taken to its limit."""
    if random.random() < 0.8:
        return "a"
    length = random.choice([51, 52, 53, 63, 64])
    return random.choice(["a" * length, "A", "a_b", "a.b", "-a", "7", '""', "a" * length])


def manifest() -> str:
    """A CronJob with a mistake now and then."""
    lines = []
    schedule = random.random()
    if schedule < 0.9:
        lines.append(f"schedule: {text(random.choice(TIMES))}")
    elif schedule < 0.97:
        lines.append(f"schedule: {random.choice(['', 'null', '~', '5', '[17 5 * * *]', '{a: b}', 'true'])}")
    if random.random() < 0.4:
        lines.append(f"timeZone: {text(random.choice(ZONES))}")
    elif random.random() < 0.05:
        lines.append(f"timeZone: {random.choice(['', 'null', '~', '5'])}")
    if random.random() < 0.2:
        seconds = random.choice(["-1", "0", "5", "600", "null", '"5"', "1.5", "5.0", "1e2", "ten", "0x10"])
        lines.append(f"startingDeadlineSeconds: {seconds}")
    if random.random() < 0.2:
        value = random.choice(["true", "false", "True", "yes", "on", '"true"', "null", "1", "", "y", "Off", "~"])
        lines.append(f"suspend: {value}")
    if random.random() < 0.1:
        value = random.choice(["Allow", "Forbid", "Replace", "allow", "", '""', "Never"])
        lines.append(f"concurrencyPolicy: {value}")
    if random.random() < 0.05:
        lines.append(f"schedule: {text(random.choice(TIMES))}")
    if random.random() < 0.05:
        lines.append(random.choice(["<<: {schedule: 17 5 * * *}", "<<: [{suspend: true}, {timeZone: UTC}]"]))
    random.shuffle(lines)
    version = random.choice(VERSIONS)
    kind = random.choice([*["CronJob"] * 30, "cronjob", "Cronjob", "CronJobs", "CRONJOB"])
    spec = "".join(f"\n  {line}" for line in lines)
    return (
        f"apiVersion: {version}\nkind: {kind}\nmetadata:\n  name: {name()}\nspec:{spec}{VALID}"
    )


def ask(content: str) -> str:
    """The fields that are refused."""
    version = content.partition("\n")[0].removeprefix("apiVersion: ")
    group = f"apis/{version}" if "/" in version else f"api/{version}"
    request = urllib.request.Request(
        f"{ADDRESS}/{group}/namespaces/default/cronjobs?dryRun=All&fieldManager=a",
        data=content.encode(), headers=USER | {"Content-Type": "application/yaml"},
    )
    context = ssl._create_unverified_context()
    try:
        with urllib.request.urlopen(request, context=context) as answer:
            answer.read()
            return ""
    except urllib.error.HTTPError as error:
        said = error.read().decode(errors="replace")
        if error.code == 404:
            return "apiVersion"
        status = json.loads(said)
        causes = status.get("details", {}).get("causes", [])
        fields = {cause.get("field", "") for cause in causes}
        kind = re.search(r"struct field \w+\.(\S+) of type", status["message"])
        return " ".join(sorted(fields)) or (kind[1] if kind else "unreadable")


def serve() -> None:
    """Starts a server without anything around it."""
    with open("/tmp/users", "w", encoding="ascii") as users:
        users.write("anyone,anyone,1\n")
    quiet = {"stdout": subprocess.DEVNULL, "stderr": subprocess.DEVNULL}
    subprocess.Popen(["/etcd", "--data-dir", "/tmp/etcd"], **quiet)
    subprocess.Popen(
        [
            "/kube-apiserver", "--etcd-servers=http://127.0.0.1:2379", "--cert-dir=/tmp/certs",
            "--authorization-mode=AlwaysAllow", "--token-auth-file=/tmp/users",
            "--service-account-issuer=https://localhost", "--service-account-key-file=/key.pem",
            "--service-account-signing-key-file=/key.pem", "--service-cluster-ip-range=10.0.0.0/24",
            "--disable-admission-plugins=ServiceAccount",
        ],
        **quiet,
    )
    context = ssl._create_unverified_context()
    ready = urllib.request.Request(f"{ADDRESS}/api/v1/namespaces/default", headers=USER)
    for _ in range(120):
        try:
            urllib.request.urlopen(ready, context=context)
            return
        except OSError:
            time.sleep(1)
    sys.exit("the server did not start")


def main() -> None:
    """Writes a number of cases with their answers."""
    count, seed = int(sys.argv[1]), int(sys.argv[2])
    random.seed(seed)
    serve()
    for _ in range(count):
        content = manifest()
        print(f"{content.encode().hex()}\t{ask(content)}", flush=True)


main()
