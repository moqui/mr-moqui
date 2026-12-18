#!/usr/bin/env python3
# This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
"""Seed the D80 coverage manifest from the T3 catalog and the four parity maps (Agent Code plan 31 §6, 09 §4.2).

    scripts/seed-coverage.py --plan <plan dir> [--out plans/agent-code/coverage/d80-manifest.tsv]

The plan dir holds 21a-T3-Catalog.md and 21b-1..4-Parity-Map-*.md. Each catalog ID and each map case ID becomes one
row with its source key, replacement, change, first gate, live gate and owner. A row that is already in the output
keeps its hand-edited columns (owner, fixture, assertion, evidence, state, note) and gets the map columns again, so a
pin refresh can rerun this. scripts/check-coverage.py checks the result.
"""

import argparse
import csv
import os
import re
import sys

FAMILIES = r"(?:MCP-LIVE|RPC|MCP|CMD|ICMD|EVT|IMP|CSET|SSET|LIM|ADP|SCM|WEB|IPC|DL|MOB|CLI|HOST)"
ID = re.compile(r"\b" + FAMILIES + r"-[A-Za-z0-9]+(?:-[A-Za-z0-9]+)*")
GATE = re.compile(r"\b(K0p|K\d+[a-f]?|C[1-5])\b")
COLUMNS = ["id", "family", "source", "map", "section", "replacement", "change", "gate", "live_gate", "owner",
           "fixture", "assertion", "evidence", "state", "note"]
KEEP = ["owner", "fixture", "assertion", "evidence", "state", "note"]
MAPS = ["21b-1-Parity-Map-API.md", "21b-2-Parity-Map-State.md", "21b-3-Parity-Map-Drivers-SCM.md",
        "21b-4-Parity-Map-Clients-Host.md"]

# Owner by family, then by map section heading prefix where a family spans owners. Owners are the roles of the
# implementation plan's work packages.
OWNER_BY_SECTION = [
    ("RPC 4.", "Git"), ("RPC 5.", "Git"), ("RPC 6.", "Environment"), ("RPC 7.", "Environment"),
    ("RPC 8.", "Devices"), ("RPC 9.", "Durable engine"), ("RPC 10.", "Agent runtime"), ("RPC 11.", "Platform"),
    ("RPC 12.", "Security"), ("MCP 1.", "Environment"), ("MCP 2.", "Devices"), ("MCP 3.", "Agent runtime"),
    ("MCP 4.", "Agent runtime"), ("MCP 6.", "Git"), ("2. Driver credentials", "Security"),
    ("5. Source control credentials", "Security"), ("8.4 Held secrets", "Security"), ("6. Machine links", "Platform"),
]
OWNER_BY_FAMILY = {
    "RPC": "Agent Code server", "MCP": "Agent Code server", "MCP-LIVE": "Agent Code server",
    "CMD": "Agent Code server", "ICMD": "Agent Code server", "EVT": "Agent Code server", "IMP": "Platform data",
    "CSET": "Clients", "SSET": "Agent Code server", "LIM": "Reliability", "ADP": "Agent runtime", "SCM": "Git",
    "WEB": "Front-end", "IPC": "Clients", "DL": "Clients", "MOB": "Clients", "CLI": "Clients", "HOST": "Platform",
}
# The gate a family's catalog rows get when no map row names one (21b-2 §5, §6, §8; 21a §1, §8).
DEFAULT_GATE = {"CSET": "K6f", "SSET": "K6f", "IMP": "K7", "LIM": "K7", "MCP-LIVE": "K7"}


def family(case_id):
    return "MCP-LIVE" if case_id.startswith("MCP-LIVE-") else case_id.split("-", 1)[0]


def cells(line):
    """Splits a Markdown table row on `|` outside backticks."""
    out, cur, tick = [], [], False
    for ch in line.strip().strip("|"):
        if ch == "`":
            tick = not tick
        if ch == "|" and not tick:
            out.append("".join(cur).strip())
            cur = []
        else:
            cur.append(ch)
    out.append("".join(cur).strip())
    return out


def tables(path):
    """Yields (section heading, row cells) for each body row of each table."""
    section = ""
    with open(path, encoding="utf-8") as f:
        for line in f:
            if line.startswith("#"):
                section = line.lstrip("#").strip()
            elif line.startswith("|") and not re.match(r"^\|[\s:|-]+\|\s*$", line):
                yield section, cells(line)


def plain(text, limit=300):
    text = re.sub(r"\[([^\]]+)\]\([^)]*\)", r"\1", text)  # links to their text
    text = text.replace("\t", " ").strip()
    return text if len(text) <= limit else text[: limit - 1] + "…"


def gates(text):
    found = GATE.findall(text)
    return (found[0], found[-1]) if found else ("", "")


def expand(text):
    """IDs in a cell, with ranges like `LIM-002–003` or `RPC-073–076` expanded."""
    ids = []
    for m in re.finditer(r"\b(" + FAMILIES + r")-(\d+)\s*[–-]\s*(?:\1-)?(\d+)\b", text):
        prefix, lo, hi = m.group(1), int(m.group(2)), int(m.group(3))
        width = len(m.group(2))
        ids += [f"{prefix}-{n:0{width}d}" for n in range(lo, hi + 1)]
    ids += ID.findall(text)
    return list(dict.fromkeys(ids))


def seed(plan):
    rows = {}

    def row(case_id):
        return rows.setdefault(case_id, {c: "" for c in COLUMNS} | {"id": case_id, "family": family(case_id)})

    # 1. The catalog: every row whose first cell is an ID
    catalog = os.path.join(plan, "21a-T3-Catalog.md")
    limit_rules = []
    for section, c in tables(catalog):
        if c and re.fullmatch(FAMILIES + r"-\d+", c[0]):
            r = row(c[0])
            r["source"] = plain(c[1].strip("`")) if len(c) > 1 else ""
            if c[0].startswith("LIM-") and len(c) > 3:
                r["source"] += " (" + c[3].strip("`") + ")"
            r["section"] = "21a " + section
            if r["family"] == "MCP-LIVE" and len(c) > 2:
                r["assertion"] = r["assertion"] or plain(c[2])
        elif c and c[0].startswith("LIM-") and len(c) > 1:
            limit_rules.append((expand(c[0]), c[1]))
    # the prose rules of 21a §8: limits to retire or keep as source evidence, and limits mapped to a rule
    with open(catalog, encoding="utf-8") as f:
        text = f.read()
    named = text[text.index("## 8. Named limits"):text.index("## 9.")]
    for line in named.splitlines():
        if line.startswith("|") or "LIM-" not in line:
            continue
        for case_id in expand(line):
            if case_id in rows:
                r = rows[case_id]
                r["replacement"] = plain(line)
                if "retire" in line or "source evidence only" in line:
                    r["state"] = "retired"
    for ids, rule in limit_rules:
        first, live = gates(rule)
        for case_id in ids:
            if case_id in rows:
                r = rows[case_id]
                r["replacement"] = plain(rule)
                r["gate"], r["live_gate"] = first or r["gate"], live or r["live_gate"]

    # 2. The maps: a cell "`ID`, `ID` · gate" names cases; a row with a gate and no ID names settings keys
    keys = {}
    for case_id, r in rows.items():
        if r["family"] in ("CSET", "SSET"):
            keys.setdefault(r["source"], []).append(case_id)
    def define(case_id, name, section, c, gate_text, dropped):
        first, live = gates(gate_text)
        r = row(case_id)
        if r["map"] and r["gate"] and not dropped:
            return  # first definition wins; later rows are cross-references
        r.update(map=name.split("-")[0], section=section, source=r["source"] or plain(c[0].strip("`")))
        if dropped:
            r.update(change="dropped", replacement=plain(c[-1]), gate=first or r["gate"] or "K7")
        else:
            r.update(replacement=plain(c[1]), change=c[2].strip() if len(c) > 2 else "", gate=first or r["gate"],
                     live_gate=live or r["live_gate"])
            if len(c) > 4:
                r["assertion"] = r["assertion"] or plain(c[4])

    for name in MAPS:
        for section, c in tables(os.path.join(plan, name)):
            dropped = section.startswith("Dropped on purpose")
            if len(c) < 2 or c[0] in ("T3 case", "Column", "T3 source", "Cases", "Rows"):
                continue
            id_cell = next((x for x in c[1:] if ID.search(x)), None)
            if id_cell is not None and (dropped or "·" in id_cell):
                # "`ID`, `ID` · gate; `ID` · gate", or a dropped row's bare IDs
                for group in id_cell.split(";"):
                    head, _, gate_text = group.partition("·")
                    for case_id in expand(head):
                        define(case_id, name, section, c, gate_text or group, dropped)
                continue
            # settings rows: keys in the first cell and a bare gate (the last cell, or the second when dropped)
            gate_cell = c[1] if dropped else c[-1]
            first, live = gates(gate_cell)
            if first and (dropped or len(c) >= 4):
                fam = "CSET" if section.startswith("5.") else "SSET" if section.startswith("6.") else None
                for key in re.findall(r"`([^`]+)`", c[0]):
                    for case_id in keys.get(key, []):
                        r = rows[case_id]
                        if fam and r["family"] != fam:
                            continue
                        if dropped:
                            r.update(map=name.split("-")[0], section=section, change="dropped",
                                     replacement=plain(c[-1]), gate=first, live_gate="")
                        elif not r["map"]:
                            r.update(map=name.split("-")[0], section=section, replacement=plain(c[1]),
                                     change=c[2].strip(), gate=first, live_gate=live)
        # IDs named only in prose (for example IMP-039): one row each, gated by the line that names them
        with open(os.path.join(plan, name), encoding="utf-8") as f:
            section = ""
            for line in f:
                if line.startswith("#"):
                    section = line.lstrip("#").strip()
                for case_id in ID.findall(line):
                    if case_id not in rows and re.search(r"\d$", case_id):
                        r = row(case_id)
                        first, live = gates(line)
                        r.update(map=name.split("-")[0], section=section, gate=first, live_gate=live,
                                 replacement=plain(line.strip().strip("|")))

    # 3. Defaults: owner from the section or family, gate from the family
    for r in rows.values():
        if not r["gate"]:
            r["gate"] = DEFAULT_GATE.get(r["family"], "K7")
        if r["live_gate"] == r["gate"]:
            r["live_gate"] = ""
        owner = next((o for prefix, o in OWNER_BY_SECTION if r["section"].startswith(prefix)), None)
        r["owner"] = owner or OWNER_BY_FAMILY[r["family"]]
        r["fixture"] = r["id"]
        r["state"] = "refused" if r["change"] == "dropped" else r["state"] or "open"
        r["change"] = r["change"] or ("source-only" if r["family"] == "LIM" else "")
    return rows


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--plan", required=True)
    ap.add_argument("--out", default="plans/agent-code/coverage/d80-manifest.tsv")
    args = ap.parse_args()
    rows = seed(args.plan)
    if os.path.exists(args.out):
        with open(args.out, encoding="utf-8") as f:
            old = {r["id"]: r for r in csv.DictReader((l for l in f if not l.startswith("#")), delimiter="\t")}
        for case_id, r in rows.items():
            if case_id in old:
                r.update({k: old[case_id][k] for k in KEEP if old[case_id].get(k)})
    order = list(OWNER_BY_FAMILY)
    ordered = sorted(rows.values(), key=lambda r: (order.index(r["family"]), r["id"]))
    os.makedirs(os.path.dirname(args.out), exist_ok=True)
    with open(args.out, "w", encoding="utf-8", newline="") as f:
        f.write("# D80 coverage manifest: one row per T3 case. Seeded by scripts/seed-coverage.py; checked by\n")
        f.write("# scripts/check-coverage.py. Edit owner, fixture, assertion, evidence, state and note by hand.\n")
        w = csv.DictWriter(f, COLUMNS, delimiter="\t", lineterminator="\n", quoting=csv.QUOTE_MINIMAL)
        w.writeheader()
        w.writerows(ordered)
    counts = {}
    for r in ordered:
        counts[r["family"]] = counts.get(r["family"], 0) + 1
    print(f"{len(ordered)} cases: " + ", ".join(f"{k} {v}" for k, v in counts.items()), file=sys.stderr)


if __name__ == "__main__":
    main()
