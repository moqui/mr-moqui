#!/usr/bin/env python3
"""Check the resource limit catalog against the code (Agent Code plan 34 section 1, CAP-01; IP-1.9).

Usage: check-limits.py [--root REPO] [--render] | --self-test

1. Read the entry points in crates/moqui-code/src/limits.rs (`pub const X: EntryPoint = EntryPoint { ... }`).
2. Read the seed rows in runtime/components/base/agent-code/data/AgentCodeLimitData.xml.
3. Each entry point dimension needs a cell row (scopeId "*") that names the entry point's enforcer, a known owner
   and a whole-number limit.
4. Each resource call in crates/moqui-code/src (a process, a thread, a socket or a file write; not in *_tests.rs)
   needs a `limit: <entry id>` comment on its line or on one of the 3 lines above it, naming a registered entry point.
5. Render the Kubernetes namespace rows (resourceType "kubernetes", scopeType "namespace") to a ResourceQuota and a
   LimitRange per namespace (Agent Code plan 01 section 6). deploy/quota/agent-code-quotas.yaml must equal the
   rendering; `--render` writes it.
Exit 0 when clean; exit 1 and print one line per fault otherwise.
"""

import argparse
import os
import re
import sys
import tempfile

LIMITS_RS = "crates/moqui-code/src/limits.rs"
SEED_XML = "runtime/components/base/agent-code/data/AgentCodeLimitData.xml"
SCAN_DIR = "crates/moqui-code/src"
QUOTA_YAML = "deploy/quota/agent-code-quotas.yaml"
QUOTA_DIMS = {
    "pods", "requests.cpu", "limits.cpu", "requests.memory", "limits.memory", "requests.ephemeral-storage",
    "limits.ephemeral-storage", "persistentvolumeclaims", "requests.storage",
}
RANGE_DIMS = {"container.max.cpu", "container.max.memory", "container.max.ephemeral-storage"}
UNITS = {"count": "", "millicores": "m", "MiB": "Mi"}
# Namespaces whose containers must set requests equal to limits (plan 01 section 6: no overcommit).
NO_OVERCOMMIT = {"runners", "verify"}
OWNERS = {
    "Platform", "Agent runtime", "Security", "Agent Code server", "Git", "Reliability",
    "Infrastructure", "Environment", "Clients", "Durable engine", "Devices", "SRE",
    "Platform data", "Front-end",
}
# A use of a resource the catalog must bound.
RESOURCE = re.compile(
    r"Command::new\(|thread::spawn\(|tokio::spawn\(|TcpStream::connect|TcpListener::bind|UdpSocket::bind"
    r"|UnixStream::connect|UnixListener::bind|File::create\(|fs::write\(|OpenOptions::new\(\)"
)
MARK = re.compile(r"//\s*limit:\s*(.+)")
LOOKBACK = 3


def entry_points(text):
    """The entry points: {id: (resource, [dimensions], enforcer)}."""
    out = {}
    for m in re.finditer(r"pub const \w+: EntryPoint = EntryPoint \{(.*?)\};", text, re.S):
        body = m.group(1)
        get = lambda name: re.search(rf'{name}: "([^"]*)"', body)
        dims = re.search(r"dimensions: &\[(.*?)\]", body, re.S)
        if not (get("id") and get("resource") and get("enforcer") and dims):
            continue
        out[get("id").group(1)] = (
            get("resource").group(1),
            re.findall(r'"([^"]+)"', dims.group(1)),
            get("enforcer").group(1),
        )
    return out


def seed_rows(text):
    rows = []
    for no, line in enumerate(text.split("\n"), 1):
        if "<moqui.agent.code.ResourceLimit " not in line:
            continue
        attrs = dict(re.findall(r' (\w+)="([^"]*)"', line))
        attrs["_line"] = no
        rows.append(attrs)
    return rows


def check_catalog(entries, rows):
    faults = []
    if not entries:
        faults.append(f"{LIMITS_RS}: no entry points found")
    seen = {}
    for r in rows:
        key = tuple(r.get(k, "") for k in ("resourceType", "scopeType", "scopeId", "dimension"))
        if key in seen:
            faults.append(f"{SEED_XML}:{r['_line']}: {'/'.join(key)} repeats line {seen[key]}")
        seen[key] = r["_line"]
        if r.get("ownerRole") not in OWNERS:
            faults.append(f"{SEED_XML}:{r['_line']}: owner {r.get('ownerRole')!r} is not a known role")
        if not re.fullmatch(r"\d+", r.get("limitValue", "")):
            faults.append(f"{SEED_XML}:{r['_line']}: limitValue {r.get('limitValue')!r} is not finite")
        if not re.fullmatch(r"\d+", r.get("windowMs", "")):
            faults.append(f"{SEED_XML}:{r['_line']}: windowMs {r.get('windowMs')!r} is not a whole number")
    for eid, (resource, dims, enforcer) in sorted(entries.items()):
        for dim in dims:
            line = seen.get((resource, "cell", "*", dim))
            if line is None:
                faults.append(f"{eid}: {resource}/{dim} has no cell ResourceLimit row in {SEED_XML}")
                continue
            row = next(r for r in rows if r["_line"] == line)
            if row.get("enforcementId") != enforcer:
                faults.append(f"{eid}: {resource}/{dim} row names enforcer {row.get('enforcementId')!r}, want {enforcer!r}")
    return faults


def render_quotas(rows, prefix=""):
    """The ResourceQuota and LimitRange of each namespace, as YAML, and the faults in the namespace rows."""
    faults = []
    spaces = {}
    for r in rows:
        if r.get("resourceType") != "kubernetes":
            continue
        where = f"{SEED_XML}:{r['_line']}"
        dim, unit, value = r.get("dimension", ""), r.get("unit", ""), r.get("limitValue", "")
        if r.get("scopeType") != "namespace" or not re.fullmatch(r"[a-z][a-z0-9-]*", r.get("scopeId", "")):
            faults.append(f"{where}: a kubernetes row needs scopeType namespace and a namespace base name")
            continue
        want = "kubernetes.ResourceQuota" if dim in QUOTA_DIMS else "kubernetes.LimitRange" if dim in RANGE_DIMS else None
        if want is None:
            faults.append(f"{where}: {dim!r} is not a quota or limit range dimension")
            continue
        if r.get("enforcementId") != want:
            faults.append(f"{where}: {dim} needs enforcer {want}")
        if unit not in UNITS or (unit == "count") != (dim in ("pods", "persistentvolumeclaims")):
            faults.append(f"{where}: {dim} has unit {unit!r}")
            continue
        if not re.fullmatch(r"\d+", value):
            continue
        ns = spaces.setdefault(r["scopeId"], {"quota": {}, "max": {}, "rev": 0})
        ns["rev"] = max(ns["rev"], int(r.get("revision", "0") or 0))
        quantity = f"{value}{UNITS[unit]}"
        if dim in QUOTA_DIMS:
            ns["quota"][dim] = quantity
        else:
            ns["max"][dim.rsplit(".", 1)[1]] = quantity
    out = [
        "# Rendered by scripts/check-limits.py --render from the ResourceLimit catalog",
        f"# ({SEED_XML}). Do not edit: change the catalog rows, then render again.",
    ]
    for base in sorted(spaces):
        ns = spaces[base]
        missing = sorted(QUOTA_DIMS - set(ns["quota"]))
        if missing:
            faults.append(f"namespace {base}: no quota row for {', '.join(missing)}")
        meta = [
            "metadata:",
            "  name: agent-code-limits",
            f"  namespace: {prefix}{base}",
            "  labels: {app.kubernetes.io/managed-by: moqui-limits}",
            f"  annotations: {{moqui.org/limit-revision: \"{ns['rev']}\"}}",
        ]
        out += ["---", "apiVersion: v1", "kind: ResourceQuota", *meta, "spec:", "  hard:"]
        out += [f"    {k}: \"{v}\"" for k, v in sorted(ns["quota"].items())]
        out += ["---", "apiVersion: v1", "kind: LimitRange", *meta, "spec:", "  limits:", "    - type: Container"]
        if ns["max"]:
            out += ["      max:"] + [f"        {k}: \"{v}\"" for k, v in sorted(ns["max"].items())]
        if base in NO_OVERCOMMIT:
            out += ["      maxLimitRequestRatio:"]
            out += [f"        {k}: \"1\"" for k in ("cpu", "ephemeral-storage", "memory")]
    return "\n".join(out) + "\n", faults


def check_code(entries, files):
    """files: [(path, text)]. Each resource call needs a `limit:` mark naming registered entry points."""
    faults = []
    for path, text in files:
        lines = text.split("\n")
        for no, line in enumerate(lines):
            code = line.split("//", 1)[0]
            if not RESOURCE.search(code):
                continue
            ids = None
            for back in range(0, LOOKBACK + 1):
                if no - back < 0:
                    break
                m = MARK.search(lines[no - back])
                if m:
                    ids = re.findall(r"[a-z][a-z0-9_]*\.[a-z][a-z0-9_.]*", m.group(1).split("(")[0])
                    break
            if ids is None:
                faults.append(f"{path}:{no + 1}: resource call with no `limit:` mark: {line.strip()}")
                continue
            unknown = [i for i in ids if i not in entries]
            if not ids or unknown:
                faults.append(f"{path}:{no + 1}: `limit:` names no registered entry point: {unknown or ids}")
    return faults


def scan(root):
    out = []
    base = os.path.join(root, SCAN_DIR)
    for dirpath, _, names in os.walk(base):
        for name in sorted(names):
            if not name.endswith(".rs") or name.endswith("_tests.rs"):
                continue
            full = os.path.join(dirpath, name)
            with open(full, encoding="utf-8") as fh:
                out.append((os.path.relpath(full, root), fh.read()))
    return out


def check(root):
    with open(os.path.join(root, LIMITS_RS), encoding="utf-8") as fh:
        entries = entry_points(fh.read())
    with open(os.path.join(root, SEED_XML), encoding="utf-8") as fh:
        rows = seed_rows(fh.read())
    rendered, faults = render_quotas(rows)
    try:
        with open(os.path.join(root, QUOTA_YAML), encoding="utf-8") as fh:
            on_disk = fh.read()
    except OSError:
        on_disk = None
    if on_disk != rendered:
        faults.append(f"{QUOTA_YAML} is not the rendering of the catalog: run scripts/check-limits.py --render")
    return check_catalog(entries, rows) + check_code(entries, scan(root)) + faults


def render(root):
    with open(os.path.join(root, SEED_XML), encoding="utf-8") as fh:
        rendered, faults = render_quotas(seed_rows(fh.read()))
    if faults:
        return faults
    os.makedirs(os.path.join(root, os.path.dirname(QUOTA_YAML)), exist_ok=True)
    with open(os.path.join(root, QUOTA_YAML), "w", encoding="utf-8") as fh:
        fh.write(rendered)
    return []


def self_test():
    rs = (
        'pub const A: EntryPoint = EntryPoint {\n    id: "a.run",\n    resource: "compute",\n'
        '    dimensions: &["slots", "bytes"],\n    enforcer: "a.Host",\n};\n'
    )

    def row(dim="slots", enforcer="a.Host", owner="Platform", value="4", scope="*"):
        return (
            f'    <moqui.agent.code.ResourceLimit resourceType="compute" scopeType="cell" scopeId="{scope}" '
            f'dimension="{dim}" revision="1" settingKey="k" unit="count" windowMs="0" ownerRole="{owner}" '
            f'enforcementId="{enforcer}" limitValue="{value}"/>'
        )

    good = "\n".join([row(), row(dim="bytes")])
    cases = [
        ("clean", good, "fn f() {\n    // limit: a.run\n    let c = Command::new(\"x\");\n}\n", 0),
        ("missing row", row(), "", 1),
        ("narrow row only", "\n".join([row(scope="p1"), row(dim="bytes")]), "", 1),
        ("wrong enforcer", "\n".join([row(enforcer="b"), row(dim="bytes")]), "", 1),
        ("bad owner", "\n".join([row(owner="Anyone"), row(dim="bytes")]), "", 1),
        ("unbounded value", "\n".join([row(value="inf"), row(dim="bytes")]), "", 1),
        ("repeat row", "\n".join([row(), row(), row(dim="bytes")]), "", 1),
        ("unmarked call", good, "fn f() {\n    std::thread::spawn(|| {});\n}\n", 1),
        ("mark too far", good, "// limit: a.run\n\n\n\n\nlet c = Command::new(\"x\");\n", 1),
        ("unknown entry", good, "// limit: b.run\nstd::fs::write(p, b);\n", 1),
        ("mark with note", good, "// limit: a.run (MAX_X)\nstd::fs::write(p, b);\n", 0),
        ("call in a comment", good, "// Command::new( is not a call\n", 0),
    ]
    bad = 0
    for name, xml, code, want in cases:
        faults = check_catalog(entry_points(rs), seed_rows(xml)) + check_code(entry_points(rs), [("x.rs", code)])
        if (len(faults) > 0) != (want > 0):
            print(f"self-test {name}: {faults}, want {'some' if want else 'none'}")
            bad += 1
    # the quota rendering
    def kube(ns, dim, unit, value, enforcer=None):
        enforcer = enforcer or ("kubernetes.LimitRange" if dim.startswith("container.") else "kubernetes.ResourceQuota")
        return (
            f'<moqui.agent.code.ResourceLimit resourceType="kubernetes" scopeType="namespace" scopeId="{ns}" '
            f'dimension="{dim}" revision="2" unit="{unit}" enforcementId="{enforcer}" limitValue="{value}"/>'
        )

    unit_of = lambda d: "count" if d in ("pods", "persistentvolumeclaims") else "millicores" if "cpu" in d else "MiB"
    full = [kube("runners", d, unit_of(d), 1) for d in sorted(QUOTA_DIMS)] + [kube("runners", "container.max.cpu", "millicores", 500)]
    yaml, faults = render_quotas(seed_rows("\n".join(full)), prefix="t-")
    quota_cases = [
        ("quota renders", not faults and "namespace: t-runners" in yaml and 'requests.cpu: "1m"' in yaml
         and 'cpu: "500m"' in yaml and "maxLimitRequestRatio" in yaml and 'limit-revision: "2"' in yaml),
        ("quota needs every dimension", bool(render_quotas(seed_rows("\n".join(full[1:])))[1])),
        ("quota unknown dimension", bool(render_quotas(seed_rows(kube("runners", "gpus", "count", 1)))[1])),
        ("quota wrong enforcer", bool(render_quotas(seed_rows(kube("runners", "pods", "count", 1, "limits.Ledger")))[1])),
        ("quota wrong unit", bool(render_quotas(seed_rows(kube("runners", "pods", "MiB", 1)))[1])),
    ]
    for name, ok in quota_cases:
        if not ok:
            print(f"self-test {name}: failed")
            bad += 1
    # the scan skips test files
    with tempfile.TemporaryDirectory() as root:
        os.makedirs(os.path.join(root, SCAN_DIR))
        with open(os.path.join(root, SCAN_DIR, "x_tests.rs"), "w", encoding="utf-8") as fh:
            fh.write("std::thread::spawn(|| {});\n")
        if scan(root):
            print("self-test scan: a test file was scanned")
            bad += 1
    total = len(cases) + len(quota_cases) + 1
    print(f"self-test: {total - bad}/{total} pass")
    return 1 if bad else 0


def main():
    here = os.path.dirname(os.path.abspath(__file__))
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=os.path.dirname(here))
    ap.add_argument("--self-test", action="store_true")
    ap.add_argument("--render", action="store_true")
    a = ap.parse_args()
    if a.self_test:
        return self_test()
    if a.render:
        faults = render(a.root)
        for fault in faults:
            print(fault)
        return 1 if faults else 0
    faults = check(a.root)
    for fault in faults:
        print(fault)
    print(f"resource limits: {len(faults)} faults")
    return 1 if faults else 0


if __name__ == "__main__":
    sys.exit(main())
