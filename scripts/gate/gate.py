#!/usr/bin/env python3
"""The app gate (docs/tools/Gate.md): ./moq gate <component> [--commit sha].

Runs the checks of scripts/gate/standard.json on a gate copy of an app's data, with the component at a commit, and
writes gate-result.json ({commit, rows: [{id, value, limit, ratchet, pass}]}). It prints PASS or FAIL per row and
exits 1 when any row fails. App values live in the app's test/perf/: gate.json, ratchet.json and asks/.

Python 3.9+ standard library only.
"""

import argparse
import datetime
import json
import math
import os
import re
import secrets
import shutil
import signal
import statistics
import subprocess
import sys
import tarfile
import time
import xml.etree.ElementTree as ET
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
GATE_COMPONENT = HERE / "component" / "app-gate"


class GateError(Exception):
    pass


def log(message):
    print(f"gate: {message}", flush=True)


# ---------------------------------------------------------------- pure parts (unit tested in test_gate.py)


def cron_field(text, low, high, names=None):
    """The values of one Quartz cron field."""
    text = text.upper()
    if names:
        for i, name in enumerate(names):
            text = text.replace(name, str(low + i))
    if text in ("*", "?"):
        return set(range(low, high + 1))
    values = set()
    for part in text.split(","):
        step = 1
        if "/" in part:
            part, step_text = part.split("/", 1)
            step = int(step_text)
        if part in ("*", "?", ""):
            start, end = low, high
        elif "-" in part:
            a, b = part.split("-", 1)
            start, end = int(a), int(b)
        else:
            start = int(part)
            end = high if step > 1 or "/" in text else start
        values.update(range(start, end + 1, step))
    return {v for v in values if low <= v <= high}


DOW_NAMES = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"]
MONTH_NAMES = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"]


def cron_interval_seconds(expression, days=8):
    """The shortest time between two fires of a Quartz cron expression (sec min hour dom month dow [year])."""
    fields = expression.split()
    if len(fields) < 6:
        raise ValueError(f"not a Quartz cron expression: {expression}")
    seconds = sorted(cron_field(fields[0], 0, 59))
    minutes = cron_field(fields[1], 0, 59)
    hours = cron_field(fields[2], 0, 23)
    dom = cron_field(fields[3], 1, 31)
    months = cron_field(fields[4], 1, 12, MONTH_NAMES)
    dow = cron_field(fields[5], 1, 7, DOW_NAMES)  # Quartz: 1 is Sunday
    start = datetime.datetime(2026, 1, 5)
    fires = []
    minute = start
    end = start + datetime.timedelta(days=days)
    while minute < end:
        quartz_dow = (minute.isoweekday() % 7) + 1
        if (minute.month in months and minute.day in dom and quartz_dow in dow and minute.hour in hours
                and minute.minute in minutes):
            base = (minute - start).total_seconds()
            fires.extend(base + s for s in seconds)
        minute += datetime.timedelta(minutes=1)
    if len(fires) < 2:
        return days * 86400
    return int(min(b - a for a, b in zip(fires, fires[1:])))


def component_jobs(component_dir):
    """The ServiceJobs a component's data files define: [{jobName, serviceName, cronExpression, paused, parameters}]."""
    jobs = {}
    for path in sorted(Path(component_dir, "data").glob("*.xml")):
        try:
            root = ET.parse(path).getroot()
        except ET.ParseError as err:
            log(f"skip {path}: {err}")
            continue
        for el in root.iter():
            tag = el.tag.split("}")[-1]
            if tag in ("moqui.service.job.ServiceJob", "ServiceJob") and el.get("jobName"):
                job = jobs.setdefault(el.get("jobName"), {"jobName": el.get("jobName"), "parameters": {}})
                for key in ("serviceName", "cronExpression", "paused", "repeatCount"):
                    if el.get(key) is not None:
                        job[key] = el.get(key)
                for child in el:
                    if child.tag.split("}")[-1] in ("parameters", "moqui.service.job.ServiceJobParameter") \
                            and child.get("parameterName"):
                        job["parameters"][child.get("parameterName")] = child.get("parameterValue")
            elif tag in ("moqui.service.job.ServiceJobParameter", "ServiceJobParameter") and el.get("jobName"):
                job = jobs.setdefault(el.get("jobName"), {"jobName": el.get("jobName"), "parameters": {}})
                job["parameters"][el.get("parameterName")] = el.get("parameterValue")
    return [j for j in jobs.values() if j.get("serviceName")]


def median_spread(values):
    values = [v for v in values if v is not None]
    if not values:
        return None, None
    return statistics.median(values), max(values) - min(values)


def percentile(values, p):
    values = sorted(v for v in values if v is not None)
    if not values:
        return None
    k = max(0, min(len(values) - 1, math.ceil(p / 100 * len(values)) - 1))  # nearest rank
    return values[k]


def noise(ratchet, standard_noise, row_noise=None):
    """max(spreadFactor x spread, minFraction x value) of a ratchet entry."""
    n = dict(standard_noise)
    n.update(row_noise or {})
    return max(n["spreadFactor"] * (ratchet.get("spread") or 0), n["minFraction"] * abs(ratchet["value"]))


def judge(row, ratchet_rows, standard):
    """Fill pass and ratchet on a row {id, value, limit, rule}: value within the limit, and within ratchet + noise
    when the rule has a ratchet. A ratchet rule with no ratchet value marks the row `ratchetMissing`."""
    rule = row.get("rule") or {}
    value, limit = row.get("value"), row.get("limit")
    ok = value is not None and row.get("error") is None
    if ok and limit is not None:
        if isinstance(limit, bool):
            ok = value == limit
        else:
            ok = value <= limit
    row["ratchet"] = None
    if rule.get("ratchet"):
        entry = ratchet_rows.get(row["id"])
        if entry is None:
            row["ratchetMissing"] = True
        else:
            bound = entry["value"] + noise(entry, standard["noise"], rule.get("noise"))
            row["ratchet"] = round(bound, 4)
            if ok and value > bound:
                ok = False
    row["pass"] = bool(ok)
    return row


FINGERPRINT_SUBS = [
    (re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}", re.I), "<uuid>"),
    (re.compile(r"\b[0-9a-f]{12,}\b", re.I), "<hex>"),
    (re.compile(r"\d+(\.\d+)?"), "<n>"),
    (re.compile(r"'[^']{0,200}'"), "'<s>'"),
    (re.compile(r'"[^"]{0,200}"'), '"<s>"'),
]
LOG_LINE = re.compile(r"^\d{4}-\d\d-\d\d \d\d:\d\d:\d\d\.\d+ +(?P<level>[A-Z]+) +\[(?P<thread>[^\]]*)\] +(?P<rest>.*)$")


def error_fingerprints(lines):
    """{fingerprint: {count, example}} of the ERROR lines of a server log."""
    out = {}
    for line in lines:
        m = LOG_LINE.match(line)
        if not m or m.group("level") != "ERROR":
            continue
        text = m.group("rest")[:400]
        for pattern, sub in FINGERPRINT_SUBS:
            text = pattern.sub(sub, text)
        entry = out.setdefault(text, {"count": 0, "example": line.strip()[:500]})
        entry["count"] += 1
    return out


def oom_lines(lines):
    return [line.strip()[:500] for line in lines if "out of memory" in line.lower()]


def asks_rows(asks_dir, screen_ids):
    """Per screen: whether its ledger exists and every row of it has a quote and a source."""
    rows = []
    for screen in screen_ids:
        path = Path(asks_dir, f"{screen}.md")
        if not path.is_file():
            rows.append({"id": f"asks.{screen}", "value": False, "limit": True, "evidence": f"no {path.name}"})
            continue
        bad, count = [], 0
        for line in path.read_text().splitlines():
            if not line.startswith("| A-"):
                continue
            count += 1
            cells = [c.strip() for c in re.split(r"(?<!\\)\|", line)[1:-1]]
            if len(cells) < 6 or not cells[1].startswith('"') or not cells[2]:
                bad.append(cells[0] if cells else line[:40])
        ok = count > 0 and not bad
        rows.append({"id": f"asks.{screen}", "value": ok, "limit": True,
                     "evidence": f"{count} asks" + (f"; no quote or source: {', '.join(bad)}" if bad else "")})
    return rows


# ---------------------------------------------------------------- the gate runtime


def git(repo, *args, capture=True):
    result = subprocess.run(["git", "-C", str(repo), *args], capture_output=capture, text=True)
    if result.returncode != 0:
        raise GateError(f"git {' '.join(args)}: {result.stderr.strip()}")
    return result.stdout.strip() if capture else ""


def find_component(name_or_path, runtime):
    path = Path(name_or_path)
    if (path / "component.xml").is_file():
        return path.resolve()
    for comp_set in ("addon", "test", "base", "dev"):
        candidate = runtime / "components" / comp_set / name_or_path
        if (candidate / "component.xml").is_file():
            return candidate.resolve()
    raise GateError(f"no component {name_or_path}: give its directory or a name under runtime/components")


def depends_on(component_dir):
    try:
        root = ET.parse(Path(component_dir, "component.xml")).getroot()
    except (ET.ParseError, OSError):
        return []
    return [el.get("name") for el in root.iter() if el.tag.split("}")[-1] == "depends-on" and el.get("name")]


def component_name(component_dir):
    try:
        root = ET.parse(Path(component_dir, "component.xml")).getroot()
        return root.get("name") or Path(component_dir).name
    except (ET.ParseError, OSError):
        return Path(component_dir).name


def resolve_depends(component_dir, runtime, extra_dirs=()):
    """{name: dir} of the components the component depends on, transitively, from the source runtime's sets and the
    component's own siblings (a repo with several components)."""
    found, todo = {}, list(depends_on(component_dir))
    siblings = Path(component_dir).parent
    while todo:
        name = todo.pop()
        if name in found:
            continue
        place = None
        for candidate in ([siblings / name] + [runtime / "components" / s / name for s in ("addon", "test")]
                          + [Path(d) / name for d in extra_dirs]):
            if (candidate / "component.xml").is_file() and any(candidate.iterdir()):
                place = candidate.resolve()
                break
        if place is None:
            if (runtime / "components" / "base" / name).is_dir():
                continue
            raise GateError(f"the component depends on {name}, which is not in runtime/components (./moq component-get "
                            f"{name}, or --components <dir with {name}>)")
        found[name] = place
        todo.extend(depends_on(place))
    return found


def export_commit(component_dir, commit, dest):
    """The component's files at the commit, from its git repository, into dest (no worktree is made)."""
    repo = Path(git(component_dir, "rev-parse", "--show-toplevel"))
    sha = git(repo, "rev-parse", "--verify", f"{commit}^{{commit}}")
    rel = Path(component_dir).resolve().relative_to(repo.resolve())
    archive = dest.parent / f"{dest.name}.tar"
    with open(archive, "wb") as out:
        subprocess.run(["git", "-C", str(repo), "archive", "--format=tar", sha, "--", str(rel) or "."], stdout=out,
                       check=True)
    tmp = dest.parent / f"{dest.name}.x"
    tmp.mkdir()
    with tarfile.open(archive) as tar:
        tar.extractall(tmp, filter="data") if sys.version_info >= (3, 12) else tar.extractall(tmp)
    shutil.move(str(tmp / rel), str(dest))
    shutil.rmtree(tmp)
    archive.unlink()
    return sha


GATE_CONF = """<?xml version="1.0" encoding="UTF-8" ?>
<!-- The app gate's conf (scripts/gate/gate.py): the load-test conf's tarpits off and no login history. The scheduler,
    mail and telemetry switches are set in the gate's environment. -->
<moqui-conf xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="http://moqui.org/xsd/mr-moqui-conf.xsd">
    <artifact-execution-facade>
        <artifact-execution type="AT_XML_SCREEN" tarpit-enabled="false"/>
        <artifact-execution type="AT_XML_SCREEN_TRANS" tarpit-enabled="false"/>
        <artifact-execution type="AT_SERVICE" tarpit-enabled="false"/>
    </artifact-execution-facade>
    <user-facade><login history-store="false"/></user-facade>
</moqui-conf>
"""


def make_runtime(work, source_runtime, component_dir, commit, data_dir, label, extra_dirs=()):
    """A runtime of its own for one gate copy: links to the source runtime's conf files, base set and install; an
    addon set with the component at the commit and its depends-on; the app-gate component; a copy of the data."""
    rt = work / f"runtime-{label}"
    rt.mkdir(parents=True)
    (rt / "conf").mkdir()
    for f in (source_runtime / "conf").iterdir():
        (rt / "conf" / f.name).symlink_to(f.resolve())
    (rt / "conf" / "GateConf.xml").write_text(GATE_CONF)
    for name in ("install", "cert"):
        if (source_runtime / name).exists():
            (rt / name).symlink_to((source_runtime / name).resolve())
    comps = rt / "components"
    (comps / "addon").mkdir(parents=True)
    (comps / "base").symlink_to((source_runtime / "components" / "base").resolve())
    (comps / "components.xml").write_text(
        '<?xml version="1.0" encoding="UTF-8" ?>\n<components>\n    <component-dir location="base"/>\n'
        '    <component-dir location="addon"/>\n</components>\n')
    # moqui test finds specs only in the fixed component sets, so app-gate is in addon.
    (comps / "addon" / "app-gate").symlink_to(GATE_COMPONENT)
    name = component_name(component_dir)
    sha = export_commit(component_dir, commit, comps / "addon" / name)
    for dep, place in resolve_depends(component_dir, source_runtime, extra_dirs).items():
        if not (comps / "addon" / dep).exists():
            (comps / "addon" / dep).symlink_to(place)
    for name in ("log", "tmp/gate", "db"):
        (rt / name).mkdir(parents=True, exist_ok=True)
    log(f"copy the gate data into {rt / 'db/embedded'}")
    subprocess.run(["cp", "-a", "--reflink=auto", str(data_dir), str(rt / "db" / "embedded")], check=True)
    for stale in ("postmaster.pid", "postmaster.opts"):
        (rt / "db" / "embedded" / "data" / stale).unlink(missing_ok=True)
    return rt, sha


class Moqui:
    """Runs the moqui binary on one gate runtime."""

    def __init__(self, binary, runtime, outbound):
        self.binary = str(binary)
        self.runtime = runtime
        self.env = dict(os.environ)
        self.env.update({
            "MOQUI_RUNTIME": str(runtime),
            "MOQUI_CONF": "conf/GateConf.xml",
            "MOQUI_SHARED_RUNTIME": "off",
            "moqui_conf__service_facade__scheduled_job_check_time": "0",
            "moqui_conf__email_client__capture_sends": "true",
            "moqui_conf__telemetry__enabled": "false",
        })
        if not outbound:
            # the gate copy holds the app's live account tokens: no call leaves this machine with them
            for key in ("HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"):
                self.env[key] = "http://127.0.0.1:9"
            self.env["NO_PROXY"] = self.env["no_proxy"] = "127.0.0.1,localhost,::1"

    def log_lines(self):
        path = self.runtime / "log" / "moqui.log"
        return path.read_text(errors="replace").splitlines() if path.exists() else []

    def spec(self, spec, request_name, request, stats_file=None, timeout=7200):
        """One `moqui test app-gate --db existing --spec <spec>` process; the spec's result JSON."""
        (self.runtime / "tmp" / "gate" / request_name).write_text(json.dumps(request))
        env = dict(self.env, MOQUI_GATE_REQUEST=request_name)
        if stats_file:
            env["MOQUI_SCRIPT_STATS_FILE"] = str(stats_file)
        console = self.runtime / "tmp" / "gate" / request_name.replace(".json", ".console.txt")
        started = time.monotonic()
        with open(console, "w") as out:
            try:
                code = subprocess.run([self.binary, "test", "app-gate", "--db", "existing", "--spec", spec],
                                      env=env, stdout=out, stderr=subprocess.STDOUT, timeout=timeout).returncode
            except subprocess.TimeoutExpired:
                code = "timeout"
        seconds = time.monotonic() - started
        result_path = self.runtime / "tmp" / "gate" / request_name.replace(".json", ".result.json")
        result = json.loads(result_path.read_text()) if result_path.exists() else None
        return {"exit": code, "seconds": seconds, "result": result, "console": str(console)}

    def serve(self, request):
        """Start the server (after GatePrepare) and return (process, url)."""
        (self.runtime / "tmp" / "gate" / "serve.json").write_text(json.dumps(request))
        ready = self.runtime / "tmp" / "gate" / "ready.txt"
        ready.unlink(missing_ok=True)
        console = open(self.runtime / "tmp" / "gate" / "serve.console.txt", "w")
        env = dict(self.env, MOQUI_GATE_REQUEST="serve.json")
        proc = subprocess.Popen([self.binary, "test", "app-gate", "--db", "existing", "--spec", "GatePrepare",
                                 "--serve", "127.0.0.1:0", "--ready-file", str(ready)],
                                env=env, stdin=subprocess.PIPE, stdout=console, stderr=subprocess.STDOUT)
        # the ready file is written once the server listens; the process's exit ends the wait too
        while proc.poll() is None and not (ready.exists() and ready.read_text().strip()):
            try:
                proc.wait(timeout=1)
            except subprocess.TimeoutExpired:
                pass
        if proc.poll() is not None:
            raise GateError(f"the gate server did not start: see {console.name}")
        return proc, ready.read_text().splitlines()[0].strip()

    @staticmethod
    def stop(proc):
        if proc.poll() is None:
            proc.stdin.close()
            try:
                proc.wait(timeout=120)
            except subprocess.TimeoutExpired:
                proc.send_signal(signal.SIGTERM)
                proc.wait()


def client_spec(binary, spec, server, out_dir, request, chromium, timeout=7200):
    env = dict(os.environ, MOQUI_TEST_GATE=json.dumps(request))
    cmd = [str(binary), "test-client", str(GATE_COMPONENT / "test" / "client" / f"{spec}.spec.js"),
           "--server", server, "--out", str(out_dir), "--timeout", "60"]
    if chromium:
        cmd += ["--chromium", str(chromium)]
    console = out_dir / f"{spec}-{request.get('profileName', 'load')}.console.txt"
    out_dir.mkdir(parents=True, exist_ok=True)
    with open(console, "w") as out:
        code = subprocess.run(cmd, env=env, stdout=out, stderr=subprocess.STDOUT, timeout=timeout).returncode
    return code, console


# ---------------------------------------------------------------- the checks


def stats_peak_mib(stats_file):
    """The highest script heap peak of the main thread in a MOQUI_SCRIPT_STATS_FILE (one JSON line per process)."""
    if not stats_file.exists():
        return None
    peak = None
    for line in stats_file.read_text().splitlines():
        try:
            data = json.loads(line)
        except json.JSONDecodeError:
            continue
        threads = (data.get("oxide") or {}).get("heap_bytes_peak_by_thread") or []
        main = [t["peak"] for t in threads if t.get("thread") in ("main", "moqui-test")]
        value = max(main) if main else max((t.get("peak", 0) for t in threads), default=0)
        peak = max(peak or 0, value)
    return None if peak is None else round(peak / 1048576, 2)


class Gate:
    def __init__(self, args):
        self.args = args
        self.standard = json.loads((HERE / "standard.json").read_text())
        self.rules = {r["id"]: r for r in self.standard["rows"]}
        self.source_runtime = Path(args.runtime or os.environ.get("MOQUI_RUNTIME") or ROOT / "runtime").resolve()
        self.component = find_component(args.component, self.source_runtime)
        self.perf = self.component / "test" / "perf"
        self.app = json.loads((self.perf / "gate.json").read_text())
        ratchet_path = self.perf / "ratchet.json"
        self.ratchet = json.loads(ratchet_path.read_text()).get("rows", {}) if ratchet_path.exists() else {}
        # the gate user may come from the environment, so a public app repository need not name a person
        self.user = os.environ.get("MOQUI_GATE_USER") or self.app.get("user")
        if not self.user:
            raise GateError("no gate user: set user in test/perf/gate.json or MOQUI_GATE_USER")
        self.job_user = os.environ.get("MOQUI_GATE_JOB_USER") or self.app.get("jobUser") or self.user
        self.rows = []
        self.evidence = {}
        self.password = secrets.token_urlsafe(18) + "9!"
        self.binary = Path(args.binary or ROOT / "target" / "release" / "moqui")
        if not self.binary.exists():
            raise GateError(f"no moqui binary at {self.binary}: ./moq build, or pass --binary")
        data = args.data or os.environ.get("MOQUI_GATE_DATA") or self.app.get("data")
        if not data:
            raise GateError("no gate data: pass --data <stopped cluster dir> or set MOQUI_GATE_DATA (docs/tools/Gate.md)")
        self.data = Path(os.path.expanduser(data)).resolve()
        if not (self.data / "data" / "PG_VERSION").is_file():
            raise GateError(f"{self.data} is not a stopped embedded cluster (no data/PG_VERSION)")
        stamp = datetime.datetime.now().strftime("%Y%m%d-%H%M%S")
        self.work = Path(args.out or self.source_runtime / "tmp" / "gate" / f"{component_name(self.component)}-{stamp}")
        self.work.mkdir(parents=True, exist_ok=False)

    def add(self, row_id, rule_id, value, limit=None, evidence=None, error=None, unit=None):
        rule = self.rules[rule_id]
        if limit is None and not isinstance(rule.get("limit"), str):
            limit = rule.get("limit")
        row = {"id": row_id, "rule": rule, "value": value, "limit": limit, "unit": unit or rule.get("unit")}
        if error:
            row["error"] = error
        if evidence:
            row["evidence"] = evidence
        self.rows.append(judge(row, self.ratchet, self.standard))

    def stricter(self, rule_id, app_value):
        base = self.rules[rule_id].get("limit")
        if app_value is None:
            return base
        return app_value if base is None or isinstance(base, (str, bool)) else min(base, app_value)

    # ---- steps

    def prepare(self, moqui):
        request = {"user": self.user, "password": self.password,
                   "removeSecondFactor": self.app.get("removeSecondFactor", True),
                   "counts": self.app.get("counts", []), "lookups": self.app.get("lookups", {})}
        run = moqui.spec("GatePrepare", "prepare.json", request)
        if run["result"] is None:
            raise GateError(f"GatePrepare wrote no result (exit {run['exit']}): see {run['console']}")
        return run["result"]

    def data_rows(self, prepared):
        production = {c["id"]: c for c in self.app.get("counts", [])}
        for c in prepared["counts"]:
            self.add(f"data.{c['id']}", "data.count", c["count"], limit=None, error=c.get("error"),
                     evidence=f"{c['entity']}: {c['count']} rows; production {production[c['id']]['production']}")
            row = self.rows[-1]
            row["limit"] = production[c["id"]]["production"]
            row["comparison"] = ">="
            row["pass"] = c["count"] is not None and c["count"] >= row["limit"]

    @staticmethod
    def fill(value, lookups):
        """{key} in the strings of a JSON value, from the GatePrepare lookups."""
        text = json.dumps(value)
        for key, found in (lookups or {}).items():
            text = text.replace("{" + key + "}", str(found).replace('"', '\\"'))
        return json.loads(text)

    def run_items(self, moqui, lookups=None):
        """Each job once, then each service `calls` times, each in a process of its own."""
        jobs = component_jobs(self.work / "runtime-candidate" / "components" / "addon" / component_name(self.component))
        excluded = self.app.get("jobs", {}).get("exclude", {})
        heap_limit = self.stricter("heap.peak", self.app.get("heapLimitMiB"))
        for job in jobs:
            name = job["jobName"]
            interval = cron_interval_seconds(job["cronExpression"]) if job.get("cronExpression") else None
            if name in excluded:
                reason = f"not run: {excluded[name]}"
                self.add(f"job.{name}.outcome", "job.outcome", False, error=reason)
                continue
            log(f"job {name} ({job['serviceName']})")
            stats = self.work / f"stats-job-{name}.jsonl"
            before = len(moqui.log_lines())
            run = moqui.spec("GateRun", f"job-{name}.json", {"kind": "job", "id": name, "service": job["serviceName"],
                             "parameters": job["parameters"], "user": self.job_user, "calls": 1}, stats)
            lines = moqui.log_lines()[before:]
            result = run["result"] or {}
            errors = result.get("errors") or ([] if run["result"] else [f"no result (exit {run['exit']})"])
            seconds = (result.get("times") or [None])[0]
            seconds = None if seconds is None else round(seconds / 1000, 1)
            ooms = oom_lines(lines)
            self.evidence[f"job.{name}"] = {"console": run["console"], "errors": errors[:3], "oom": ooms[:3]}
            self.add(f"job.{name}.outcome", "job.outcome", not errors and not ooms,
                     evidence=(errors + ooms)[0][:300] if errors or ooms else
                     ("paused in the data; " if job.get("paused") == "Y" else "") + f"{seconds} s")
            self.add(f"job.{name}.seconds", "job.seconds", seconds, limit=interval,
                     evidence=f"cron {job.get('cronExpression')}, interval {interval} s")
            self.add(f"heap.job.{name}", "heap.peak", stats_peak_mib(stats), limit=heap_limit)
            self.ooms.extend(ooms)
            if job.get("repeatCount") == "1":
                # a one-time job is a migration: it runs again on the same data, as after a failed deploy
                again = moqui.spec("GateRun", f"job-{name}-again.json", {"kind": "job", "id": name,
                                   "service": job["serviceName"], "parameters": job["parameters"],
                                   "user": self.job_user, "calls": 1})
                errors = (again["result"] or {}).get("errors") or \
                    ([] if again["result"] else [f"no result (exit {again['exit']})"])
                self.add(f"job.{name}.again", "job.outcome", not errors,
                         evidence=errors[0][:300] if errors else "a second run on the migrated copy")
        for service in self.app.get("services", []):
            name = service["name"]
            sid = service.get("id", name)
            log(f"service {name}")
            stats = self.work / f"stats-service-{sid}.jsonl"
            before = len(moqui.log_lines())
            run = moqui.spec("GateRun", f"service-{re.sub(r'[^A-Za-z0-9._-]', '_', sid)}.json",
                             {"kind": "service", "id": sid, "service": name,
                              "parameters": self.fill(service.get("parameters", {}), lookups),
                              "user": self.user, "calls": service.get("calls", 20)}, stats)
            lines = moqui.log_lines()[before:]
            result = run["result"] or {}
            times = result.get("times") or []
            errors = result.get("errors") or ([] if run["result"] else [f"no result (exit {run['exit']})"])
            self.ooms.extend(oom_lines(lines))
            limit = self.stricter("service.p95", service.get("limitMs"))
            self.add(f"service.{sid}.p95", "service.p95", percentile(times, 95), limit=limit,
                     error=errors[0][:300] if errors else None,
                     evidence=f"{len(times)} calls, median {percentile(times, 50)} ms, max {max(times) if times else None} ms")
            self.add(f"heap.service.{sid}", "heap.peak", stats_peak_mib(stats), limit=heap_limit)

    def walk(self, url, profile_name, lookups):
        profile = self.standard["profiles"][profile_name]
        screens = []
        for screen in self.app["screens"]:
            path = screen["path"]
            for key, value in lookups.items():
                path = path.replace("{" + key + "}", str(value))
            screens.append(dict(screen, path=path))
        request = {"profileName": profile_name, "profile": profile, "runs": self.args.runs,
                   "settleMs": self.standard["walk"]["settleMs"], "user": self.user, "password": self.password,
                   "screens": screens, "actions": self.app.get("actions", []), "screenshots": True}
        out = self.work / "client"
        log(f"walk {profile_name}: {len(screens)} screens x {self.args.runs} runs")
        code, console = client_spec(self.binary, "GateWalk", url, out, request, self.args.chromium)
        result_path = out / f"walk-{profile_name}.json"
        if not result_path.exists():
            raise GateError(f"the {profile_name} walk wrote no result (exit {code}): see {console}")
        return json.loads(result_path.read_text())

    def walk_rows(self, walk, profile_name):
        limits = self.app.get("limits", {})
        by_screen = {}
        for run in walk["runs"]:
            for s in run["screens"]:
                by_screen.setdefault(s["id"], []).append(s)
        for screen_id, runs in by_screen.items():
            pid = f"{profile_name}.{screen_id}"
            errors = [r.get("error") for r in runs if r.get("error")]
            first = runs[0]
            shot = first.get("screenshot")
            for key in ("lcp", "fcp", "ttfb", "tbt", "cls"):
                med, spread = median_spread([r.get(key) for r in runs])
                if med is not None and key != "cls":
                    med = round(med)
                if med is not None and key == "cls":
                    med = round(med, 3)
                self.add(f"{pid}.{key}", key, med, limit=self.stricter(key, limits.get(key)),
                         error=errors[0] if errors and med is None else None,
                         evidence=f"runs {[r.get(key) if r.get(key) is None else round(r.get(key), 3) for r in runs]}; spread {spread}"
                         + (f"; {shot}" if shot else ""))
                self.rows[-1]["spread"] = spread
            overflow = max((r.get("overflowPx") or 0) for r in runs)
            self.add(f"{pid}.overflow", "overflow", overflow, unit="px", evidence=shot)
            image = [r.get("image") or {} for r in runs]
            worst = max((i.get("worstRatio") or 0) for i in image)
            worst_example = next((i.get("worst") for i in image if i.get("worst")), None)
            self.add(f"{pid}.image.ratio", "image.ratio", round(worst, 2),
                     evidence=json.dumps((worst_example or [None])[0])[:300]
                     + f"; literal reading (area x DPR): {round(max((i.get('worstRatioLiteral') or 0) for i in image), 2)}")
            self.add(f"{pid}.image.dimensions", "image.dimensions", max((i.get("missingDimensions") or 0) for i in image))
            self.add(f"{pid}.image.firstScreenMP", "image.firstScreenMP",
                     round(max((i.get("firstScreenMP") or 0) for i in image), 2))
            for r in runs:
                problems = r.get("problems") or {}
                self.js_errors.extend((r.get("jsErrors") or []) + problems.get("js", []))
                self.http5xx.extend(problems.get("http5xx", []))
                for path in r.get("requests") or []:
                    self.requests[path.split("?")[0]] = self.requests.get(path.split("?")[0], 0) + 1
            if first.get("error") and not any(row["id"].startswith(pid) and row.get("error") for row in self.rows):
                self.add(f"{pid}.shown", "errors.js", 1, error=first["error"], evidence=shot)
        actions = {}
        for run in walk["runs"]:
            for s in run["screens"]:
                for a in s.get("actions") or []:
                    actions.setdefault(a["id"], []).append(a)
        app_actions = {a["id"]: a for a in self.app.get("actions", [])}
        for action_id, runs in actions.items():
            pid = f"{profile_name}.{action_id}"
            med, spread = median_spread([a.get("ms") for a in runs])
            errors = [a.get("error") for a in runs if a.get("error")]
            limit = app_actions.get(action_id, {}).get("limitMs")
            self.add(f"{pid}.span", "span", None if med is None else round(med), limit=limit,
                     error=errors[0] if errors and med is None else None,
                     evidence=f"runs {[a.get('ms') if a.get('ms') is None else round(a['ms']) for a in runs]}"
                     + (f"; errors {errors[:2]}" if errors else "")
                     + "".join(f"; {a['screenshot']}" for a in runs if a.get("screenshot")))
            self.rows[-1]["spread"] = spread
            inp, _ = median_spread([a.get("inp") for a in runs if a.get("inp")])
            self.add(f"{pid}.inp", "inp", None if inp is None else round(inp),
                     error="no input event timed" if inp is None else None)

    def load(self, url):
        cfg = self.app.get("load") or {}
        peak = cfg.get("peakRequestsPerSecond")
        if not peak:
            self.add("load.http5xx", "load.http5xx", None, error="no load.peakRequestsPerSecond in gate.json")
            return
        top = sorted(self.requests.items(), key=lambda kv: -kv[1])[: self.standard["load"]["topRequests"]]
        if not top:
            self.add("load.http5xx", "load.http5xx", None, error="the walk recorded no app request to replay")
            return
        multiplier = self.standard["load"]["multiplier"]
        rate = round(peak * multiplier, 2)
        request = {"user": self.user, "password": self.password, "rate": rate, "users": cfg.get("users", 20),
                   "durationSeconds": self.args.load_seconds or self.standard["load"]["durationSeconds"],
                   "requests": [{"path": p, "name": p} for p, _ in top]}
        log(f"load: {len(top)} requests at {rate}/s ({multiplier} x peak {peak}/s) for {request['durationSeconds']} s")
        out = self.work / "client"
        code, console = client_spec(self.binary, "GateLoad", url, out, request, self.args.chromium)
        result_path = out / "load.json"
        if not result_path.exists():
            self.add("load.http5xx", "load.http5xx", None, error=f"the load wrote no result (exit {code}): {console}")
            return
        stats = json.loads(result_path.read_text())
        errors = stats.get("errors", 0)
        p95 = (stats.get("latency") or {}).get("p95")
        self.add("load.http5xx", "load.http5xx", errors,
                 evidence=f"{stats.get('requests')} requests at {rate}/s; first errors: {json.dumps(stats.get('errorSamples', stats.get('samples', [])))[:300]}")
        self.add("load.p95", "load.p95", None if p95 is None else round(p95), limit=cfg.get("p95LimitMs"))

    def run(self):
        args = self.args
        self.ooms, self.js_errors, self.http5xx, self.requests = [], [], [], {}
        rt, sha = make_runtime(self.work, self.source_runtime, self.component, args.commit, self.data, "candidate",
                               args.components or ())
        self.commit = sha
        moqui = Moqui(self.binary, rt, args.allow_outbound)
        log(f"gate runtime {rt}, {component_name(self.component)} at {sha}")
        only = set(args.only.split(",")) if args.only else None
        want = lambda step: only is None or step in only
        prepared = self.prepare(moqui)
        self.evidence["prepare"] = prepared
        if want("data"):
            self.data_rows(prepared)
        if want("jobs"):
            self.run_items(moqui, prepared.get("lookups"))
        server, url = None, None
        try:
            if want("walk") or want("load"):
                server, url = moqui.serve({"user": self.user, "password": self.password, "counts": [],
                                           "lookups": {}})
                log(f"gate server {url}")
            if want("walk"):
                for profile_name in args.profiles.split(","):
                    self.walk_rows(self.walk(url, profile_name, prepared.get("lookups", {})), profile_name)
                self.add("errors.js", "errors.js", len(self.js_errors),
                         evidence="; ".join(sorted(set(e[:160] for e in self.js_errors))[:5]) or None)
            if want("load"):
                self.load(url)
            if want("walk") or want("load"):
                self.add("errors.http5xx", "errors.http5xx", len(self.http5xx),
                         evidence="; ".join(sorted(set(e[:160] for e in self.http5xx))[:5]) or None)
        finally:
            if server:
                Moqui.stop(server)
        lines = moqui.log_lines()
        self.ooms.extend(oom_lines(lines))
        self.add("oom.lines", "oom.lines", len(set(self.ooms)), evidence="; ".join(sorted(set(self.ooms))[:3]) or None)
        fingerprints = error_fingerprints(lines)
        base_fp = self.base_fingerprints()
        new = {fp: e for fp, e in fingerprints.items() if fp not in base_fp}
        (self.work / "error-fingerprints.json").write_text(json.dumps(fingerprints, indent=1))
        self.add("errors.newServer", "errors.newServer", len(new),
                 evidence=("against base " + args.base if args.base else "no --base: every fingerprint counts")
                 + "; " + "; ".join(f"{e['count']}x {e['example'][:200]}" for e in list(new.values())[:5]))
        if want("asks"):
            for row in asks_rows(self.perf / "asks", [s["id"] for s in self.app["screens"]]):
                self.add(row["id"], "asks.ledger", row["value"], evidence=row["evidence"])
        missing = [r["id"] for r in self.rows if r.get("ratchetMissing")]
        self.add("ratchet.coverage", "ratchet.coverage", len(missing),
                 evidence=(f"no ratchet.json row for {len(missing)}: " + ", ".join(missing[:8])
                           + (" ..." if len(missing) > 8 else "")) if missing else None)
        return self.finish()

    def base_fingerprints(self):
        if not self.args.base:
            return {}
        log(f"base run at {self.args.base}: the jobs and the services again, for the server error fingerprints")
        rt, _ = make_runtime(self.work, self.source_runtime, self.component, self.args.base, self.data, "base",
                             self.args.components or ())
        moqui = Moqui(self.binary, rt, self.args.allow_outbound)
        saved = (self.rows, self.ooms, self.evidence)
        self.rows, self.ooms, self.evidence = [], [], {}
        try:
            self.run_items(moqui, self.prepare(moqui).get("lookups"))
        finally:
            self.base_rows = self.rows
            self.rows, self.ooms, self.evidence = saved
        return error_fingerprints(moqui.log_lines())

    def finish(self):
        result = {
            "commit": self.commit, "component": component_name(self.component), "base": self.args.base,
            "data": str(self.data), "profiles": self.args.profiles.split(","), "runs": self.args.runs,
            "finished": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
            "pass": all(r["pass"] for r in self.rows),
            "rows": [{k: v for k, v in r.items() if k not in ("rule",)} for r in self.rows],
        }
        path = self.work / "gate-result.json"
        path.write_text(json.dumps(result, indent=1))
        (self.work / "evidence.json").write_text(json.dumps(self.evidence, indent=1, default=str))
        if self.args.write_ratchet:
            self.write_ratchet()
        width = max(len(r["id"]) for r in self.rows)
        for r in self.rows:
            limit = r["limit"] if r.get("ratchet") is None else f"{r['limit']} / ratchet {r['ratchet']}"
            note = f"  ({r['error']})" if r.get("error") else ""
            print(f"{'PASS' if r['pass'] else 'FAIL'}  {r['id']:<{width}}  {r['value']}  limit {limit}{note}")
        failed = sum(1 for r in self.rows if not r["pass"])
        print(f"\n{'PASS' if not failed else 'FAIL'}: {len(self.rows) - failed} of {len(self.rows)} rows pass. {path}")
        if not self.args.keep:
            self.tidy()
        return 0 if not failed else 1

    def write_ratchet(self):
        rows = dict(self.ratchet)
        for r in self.rows:
            if (r.get("rule") or {}).get("ratchet") and r["value"] is not None and r.get("error") is None:
                rows[r["id"]] = {"value": r["value"], "spread": r.get("spread") or 0}
        path = self.perf / "ratchet.json"
        path.write_text(json.dumps({"about": "Written by ./moq gate --write-ratchet; median of the runs and their spread",
                                    "commit": self.commit, "rows": rows}, indent=1, sort_keys=True) + "\n")
        log(f"wrote {len(rows)} ratchet rows to {path}")

    def tidy(self):
        """Keep the results only: gate-result.json, evidence.json, the error fingerprints, the walk and load JSON and
        the screenshots of failed rows. The gate runtimes (data copies, logs) go."""
        keep_shots = set()
        for r in self.rows:
            if not r["pass"]:
                keep_shots.update(re.findall(r"\S+\.png", r.get("evidence") or ""))
        for rt in self.work.glob("runtime-*"):
            shutil.rmtree(rt, ignore_errors=True)
        client = self.work / "client"
        if client.exists():
            for f in client.rglob("*"):
                if f.is_file() and f.suffix == ".png" and str(f) not in keep_shots:
                    f.unlink()
        for f in self.work.glob("stats-*.jsonl"):
            f.unlink()


def main(argv=None):
    p = argparse.ArgumentParser(prog="moq gate", description=__doc__.split("\n\n")[0])
    p.add_argument("component", help="the component's directory, or its name under runtime/components")
    p.add_argument("--commit", default="HEAD", help="the commit of the component's repository to gate (HEAD)")
    p.add_argument("--base", help="the base commit: its server error fingerprints are not new")
    p.add_argument("--data", help="a stopped embedded cluster directory, the gate data (MOQUI_GATE_DATA)")
    p.add_argument("--runtime", help="the source runtime (MOQUI_RUNTIME, else runtime/)")
    p.add_argument("--components", action="append", help="a directory to find depends-on components in (repeatable)")
    p.add_argument("--binary", help="the moqui binary (target/release/moqui)")
    p.add_argument("--chromium", help="the Chromium for the walk")
    p.add_argument("--profiles", default="mobile,desktop")
    p.add_argument("--runs", type=int, default=3)
    p.add_argument("--only", help="steps: data,jobs,walk,load,asks (all by default)")
    p.add_argument("--load-seconds", type=int, help="the load's length (standard.json: 300)")
    p.add_argument("--allow-outbound", action="store_true",
                   help="let the gate server call other hosts (off: the copy's account tokens stay on this machine)")
    p.add_argument("--write-ratchet", action="store_true", help="write the measured values as the app's ratchet.json")
    p.add_argument("--out", help="the result directory (runtime/tmp/gate/<component>-<time>)")
    p.add_argument("--keep", action="store_true", help="keep the gate runtimes and every file of the run")
    args = p.parse_args(argv)
    try:
        return Gate(args).run()
    except GateError as err:
        print(f"gate: {err}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
