#!/usr/bin/env python3
"""Check the D80 coverage manifest (IP-0.9).

Usage: check-coverage.py [--manifest PATH] [--root REPO] | --self-test

Checks: the header, unique IDs, owner role, gate and live gate shape, state, and evidence.
A row in state fixture or pass must name evidence as `path::fn` items, separated by "; ".
The file must exist under the repo root, and it must define `fn <name>`.
Exit 0 when the manifest is clean; exit 1 and print one line per fault otherwise.
"""

import argparse
import os
import re
import sys
import tempfile

COLUMNS = [
    "id", "family", "source", "map", "section", "replacement", "change", "gate", "live_gate",
    "owner", "fixture", "assertion", "evidence", "state", "note",
]
OWNERS = {
    "Platform", "Agent runtime", "Security", "Agent Code server", "Git", "Reliability",
    "Infrastructure", "Environment", "Clients", "Durable engine", "Devices", "SRE",
    "Platform data", "Front-end",
}
STATES = {"open", "fixture", "pass", "blocked", "retired", "refused"}
GATE = re.compile(r"^(K0p|K\d+[a-f]?|C[1-5])$")
NEEDS_EVIDENCE = {"fixture", "pass"}


def check(text, root):
    faults = []
    lines = text.split("\n")
    rows = [(n + 1, line) for n, line in enumerate(lines) if line and not line.startswith("#")]
    if not rows:
        return ["no header"]
    head_no, head = rows[0]
    if head.split("\t") != COLUMNS:
        return [f"line {head_no}: header is not {chr(9).join(COLUMNS)!r}"]
    seen = {}
    fn_cache = {}
    for no, line in rows[1:]:
        f = line.split("\t")
        if len(f) != len(COLUMNS):
            faults.append(f"line {no}: {len(f)} columns, want {len(COLUMNS)}")
            continue
        r = dict(zip(COLUMNS, f))
        rid = r["id"]
        if not rid:
            faults.append(f"line {no}: empty id")
        elif rid in seen:
            faults.append(f"line {no}: {rid} repeats line {seen[rid]}")
        else:
            seen[rid] = no
        if r["owner"] not in OWNERS:
            faults.append(f"line {no}: {rid} owner {r['owner']!r} is not a known role")
        if not GATE.match(r["gate"]):
            faults.append(f"line {no}: {rid} gate {r['gate']!r} is not K0p, K<n>[a-f] or C1-C5")
        if r["live_gate"] and not GATE.match(r["live_gate"]):
            faults.append(f"line {no}: {rid} live gate {r['live_gate']!r} has a bad shape")
        if r["state"] not in STATES:
            faults.append(f"line {no}: {rid} state {r['state']!r} is not one of {sorted(STATES)}")
        if r["state"] in NEEDS_EVIDENCE:
            items = [e.strip() for e in r["evidence"].split(";") if e.strip()]
            if not items:
                faults.append(f"line {no}: {rid} is {r['state']} with no evidence")
            for item in items:
                path, sep, fn = item.partition("::")
                if not sep or not path or not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", fn):
                    faults.append(f"line {no}: {rid} evidence {item!r} is not path::fn")
                    continue
                full = os.path.normpath(os.path.join(root, path))
                if not full.startswith(os.path.normpath(root) + os.sep):
                    faults.append(f"line {no}: {rid} evidence {path!r} is outside the repo")
                    continue
                if full not in fn_cache:
                    try:
                        with open(full, encoding="utf-8") as fh:
                            fn_cache[full] = fh.read()
                    except OSError:
                        fn_cache[full] = None
                body = fn_cache[full]
                if body is None:
                    faults.append(f"line {no}: {rid} evidence file {path!r} is missing")
                elif not re.search(rf"\bfn {re.escape(fn)}\b", body):
                    faults.append(f"line {no}: {rid} evidence fn {fn!r} is not in {path!r}")
    return faults


def self_test():
    head = "\t".join(COLUMNS)

    def row(**kw):
        r = {c: "" for c in COLUMNS}
        r.update(id="X-1", family="X", owner="Platform", gate="K7", fixture="X-1", state="open")
        r.update(kw)
        return "\t".join(r[c] for c in COLUMNS)

    with tempfile.TemporaryDirectory() as root:
        os.makedirs(os.path.join(root, "src"))
        with open(os.path.join(root, "src", "t.rs"), "w", encoding="utf-8") as fh:
            fh.write("#[test]\nfn good_case() {}\n")
        cases = [
            ("clean", [row(), row(id="X-2", gate="C3", live_gate="K6f")], 0),
            ("bad header", ["id\tfamily"], 1),
            ("repeat id", [row(), row()], 1),
            ("bad owner", [row(owner="Nobody")], 1),
            ("bad gate", [row(gate="K")], 1),
            ("bad live gate", [row(live_gate="C9")], 1),
            ("bad state", [row(state="done")], 1),
            ("fixture no evidence", [row(state="fixture")], 1),
            ("evidence ok", [row(state="pass", evidence="src/t.rs::good_case")], 0),
            ("evidence fn missing", [row(state="pass", evidence="src/t.rs::other")], 1),
            ("evidence file missing", [row(state="pass", evidence="src/u.rs::good_case")], 1),
            ("evidence escapes", [row(state="pass", evidence="../t.rs::good_case")], 1),
            ("evidence shape", [row(state="pass", evidence="src/t.rs")], 1),
            ("short row", [row().rsplit("\t", 1)[0]], 1),
        ]
        bad = 0
        for name, body, want in cases:
            lines = body if name == "bad header" else [head] + body
            got = len(check("# c\n" + "\n".join(lines) + "\n", root))
            if (got > 0) != (want > 0):
                print(f"self-test {name}: {got} faults, want {'some' if want else 'none'}")
                bad += 1
    print(f"self-test: {len(cases) - bad}/{len(cases)} pass")
    return 1 if bad else 0


def main():
    here = os.path.dirname(os.path.abspath(__file__))
    ap = argparse.ArgumentParser()
    ap.add_argument("--manifest", default=None)
    ap.add_argument("--root", default=os.path.dirname(here))
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    if a.self_test:
        return self_test()
    path = a.manifest or os.path.join(a.root, "plans/agent-code/coverage/d80-manifest.tsv")
    with open(path, encoding="utf-8") as fh:
        faults = check(fh.read(), a.root)
    for fault in faults:
        print(fault)
    print(f"{path}: {len(faults)} faults")
    return 1 if faults else 0


if __name__ == "__main__":
    sys.exit(main())
