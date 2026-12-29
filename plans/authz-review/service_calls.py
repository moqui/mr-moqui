#!/usr/bin/env python3
"""Inventory service calls, candidate direct grants and inherited grants. Run from the repository root.

    python3 -I plans/authz-review/service_calls.py /tmp/calls.tsv

This is source evidence, not the authorization engine. A dynamic name, a wrapper, a pattern, a module
shared by several services or a data-dependent rule needs a focused test of the winning grant. XML and
JS with no direct grant may be authorized through an ancestor. Results include grants and denials.
"""
import bisect
import collections
import csv
import functools
import pathlib
import re
import sys
import xml.parsers.expat

ROOT = pathlib.Path("runtime/components")
SETS = ("base", "addon", "dev", "test")
TAGS = {
    "artifacts", "ArtifactGroupMember", "authz", "ArtifactAuthz", "filters", "ArtifactAuthzFilter",
    "artifactGroups", "ArtifactGroup", "userGroups", "UserGroup",
}
VERBS = {"create": "create", "store": "update", "update": "update", "delete": "delete",
         "view": "view", "find": "view", "get": "view", "search": "view"}
AREAS = [
    ("M3", r"^base/|^crates/"),
    ("M1", r"insights|capabilit|appaccess"),
    ("M2", r"storeadmin|carrier|knowledge|theme|audience|quote"),
    ("M4", r"project"),
    ("M5", r"evidence|party|settings|policy"),
    ("M6", r"warehouse|facility|production|manufactur|inventory|maintenance|stock|quality"),
    ("M7", r"ledger|account|financial|payment|invoice|refund"),
    ("M9", r"people|humanres|customer|support|marketing|request|employee|payroll"),
    ("M8", r"order|commerce|product|shipment|purchas|sales|shop|catalog"),
]
JS = re.compile(r"\bec\.service\.(sync|async|special)\s*\(\s*\)\s*\.name\s*\(\s*"
                r"|\bec\.service\.(job|runJob|runJobNow|callXml)\s*\(\s*"
                r"|(?<![\w$])((?:checked)?(?:call|probe))\s*\(\s*(?!\s*\))", re.I)
RUST = re.compile(r"\b(?:service::(?:call::)?|call::)(sync|sync_with|sync_with_owned|sync_checked|async_call|"
                  r"call_future|start_future|run_job_now|run_job_now_locked|register_on_end)\s*\(\s*&?")
ARG = re.compile(r"""(?P<q>['"`])([^'"\n`]+)(?P=q)\s*(?=[,)])""")
PRIVATE = {"test", "tests", "acceptance", "testdata", "node_modules", "target", "libs", "dist", ".git", "build"}
members = collections.defaultdict(list)
patterns = []
grants = {}
filters = collections.defaultdict(set)
definitions = {}
edges = []


def action(name):
    verb = name.split("#")[0].split(".")[-1]
    return VERBS.get(verb, "all")


def area(path):
    return next((batch for batch, terms in AREAS if re.search(terms, path, re.I)), "R1")


def source(path, caller):
    if path.endswith(".secas.xml"):
        return "ECA"
    if "/mr-pass/" in path:
        return "portal"
    if "/mr-marble/" in path:
        return "Marble"
    if "/mr-boss/" in path:
        return "BOSS"
    if "notification" in caller.lower():
        return "notification"
    return "caller"


def add(path, line, caller, kind, name, mode, identity=None):
    if not name:
        return
    dynamic = name.startswith("?") or "$" in name
    edges.append((area(path), identity or source(path, caller), path, line, caller, kind, mode, name, dynamic))


def parse(path, text):
    """Collect XML contexts first. Embedded JS calls keep the surrounding service as their caller."""
    parser = xml.parsers.expat.ParserCreate()
    frames = []
    context = []
    caller = "component://" + path.split("/", 1)[1]
    service_path = path.split("/service/")[-1].removesuffix(".xml").replace("/", ".")
    delayed = None

    def start(tag, attrs):
        nonlocal caller, delayed
        tag = tag.split(".")[-1]
        line = parser.CurrentLineNumber
        frames.append((tag, attrs, caller, delayed))
        if tag in TAGS:
            def field(name):
                return next((row[name] for kind, row, _, _ in reversed(frames) if kind in TAGS and name in row), "")
            group = field("artifactGroupId")
            grant = field("artifactAuthzId")
            if tag in ("artifacts", "ArtifactGroupMember") and attrs.get("artifactName") and attrs.get(
                    "artifactTypeEnumId") in ("AT_SERVICE", "AT_XML_SCREEN", "AT_XML_SCREEN_TRANS"):

                name = attrs["artifactName"]
                entry = (group, attrs.get("inheritAuthz") == "Y", attrs["artifactTypeEnumId"])
                if attrs.get("nameIsPattern") == "Y":
                    try:
                        patterns.append((re.compile(name), entry))
                    except re.error:
                        print(f"Inspect pattern at {path}:{line}", file=sys.stderr)
                else:
                    members[name].append(entry)
            elif tag in ("authz", "ArtifactAuthz") and grant:
                grants[grant] = (group, field("userGroupId"), field("authzTypeEnumId"), field("authzActionEnumId"))
            elif tag in ("filters", "ArtifactAuthzFilter") and grant:
                filters[grant].add(field("entityFilterSetId"))
        elif tag == "service" and attrs.get("verb") and "/service/" in path:
            noun = "#" + attrs["noun"] if attrs.get("noun") else ""
            caller = service_path + "." + attrs["verb"] + noun
            definitions[caller] = (attrs.get("authz-action", action(caller)), attrs.get("authenticate", "true"),
                                   attrs.get("read-only", "false"))
            context.append((line, caller))
        elif tag == "seca":
            caller = attrs.get("service", caller)
            delayed = attrs.get("when")
            context.append((line, caller))
        elif tag == "service-call":
            mode = "disabled" if attrs.get("disable-authz") == "true" else "default"
            add(path, line, caller, delayed or "XML", attrs.get("name"), mode)
        elif tag == "ServiceJob" and attrs.get("serviceName"):
            add(path, line, attrs.get("jobName", caller), "job", attrs["serviceName"], "scheduled", "job")
        elif tag in ("transition", "service") and attrs.get("service-name"):
            add(path, line, caller, tag, attrs["service-name"], "default")

    def end(tag):
        nonlocal caller, delayed
        _, _, prior, delayed = frames.pop()
        if prior != caller:
            caller = prior
            context.append((parser.CurrentLineNumber + 1, caller))

    parser.StartElementHandler = start
    parser.EndElementHandler = end
    try:
        parser.Parse(text, True)
    except xml.parsers.expat.ExpatError as exc:
        print(f"Inspect XML at {path} {exc}", file=sys.stderr)
    return context


def script(path, text, context):
    """Record literal targets, retaining unresolved expressions for review. Never execute scanned scripts."""
    lines = [match.start() for match in re.finditer("\n", text)]
    offsets = [line for line, _ in context]
    rust = path.endswith(".rs")
    constants = {}
    for key, value in re.findall(r"""\bconst\s+(\w+)\s*=\s*["']([a-zA-Z][.\w#]+)["'](?!\s*\+)""", text):
        # Several independent XML service bodies may use the same local name for different targets.
        constants[key] = value if constants.get(key, value) == value else None
    for match in (RUST if rust else JS).finditer(text):
        line = bisect.bisect_left(lines, match.start()) + 1
        prefix = text[text.rfind("\n", 0, match.start()) + 1:match.start()]
        if prefix.lstrip().startswith(("//", "*", "<!--")) or prefix.endswith("function "):
            continue
        if prefix.endswith((".prototype.", "Object.", ".hasOwnProperty.")):
            continue
        index = bisect.bisect_right(offsets, line) - 1
        caller = context[index][1] if index >= 0 else path
        kind = next(value for value in match.groups() if value)
        target = ARG.match(text, match.end())
        name = target[2] if target else "?" + re.split(r"[,\n)]", text[match.end():match.end()+100])[0].strip()
        if name.startswith("?") and name[1:] in ("this", "null", "undefined", ""):
            continue
        if not target:
            expr = name[1:].strip()
            key = re.fullmatch(r"""["'](create#|update#|store#|delete#)["']\s*\+\s*(\w+)""", expr)
            suffix = re.fullmatch(r"""(\w+)\s*\+\s*["']([\w.#]+)["']""", expr)
            if key and constants.get(key[2]):
                name = key[1] + constants[key[2]]
            elif suffix and constants.get(suffix[1]):
                name = constants[suffix[1]] + suffix[2]
            elif constants.get(expr) and "#" in constants[expr]:
                name = constants[expr]
        if rust:
            mode = "inspect-options" if kind in ("sync_with", "sync_with_owned", "sync_checked") else "default"
        elif match[3]:
            mode = "helper"
        else:
            chain = text[match.end():match.end()+600].split(".call(", 1)[0].split(";", 1)[0]
            mode = "disabled" if ".disableAuthz(" in chain else "default"
        add(path, line, caller, kind, name, mode)


@functools.cache
def candidates(name, inherited):
    if name.startswith("?") or "$" in name:
        return ""
    found = set()
    direct = members.get(name, [])
    for group, passes, kind in direct + [entry for pattern, entry in patterns if pattern.fullmatch(name)]:
        if (name.startswith("component://") and kind == "AT_SERVICE") or (
                not name.startswith("component://") and kind != "AT_SERVICE"):
            continue
        if inherited and not passes:
            continue
        for grant, role, decision, act in by_group[group]:
            scope = ",".join(sorted(filters[grant])) or "-"
            found.add("/".join([role, decision.removeprefix("AUTHZT_"), act.removeprefix("AUTHZA_"), grant, scope]))
    return ";".join(sorted(found))


if __name__ == "__main__":
    for component_set in SETS:
        for component in sorted((ROOT / component_set).glob("*")):
            if component.name == "template":
                continue
            for directory in ("data", "entity", "service", "screen", "script", "src", "template"):
                for file in sorted((component / directory).rglob("*")):
                    if file.suffix not in (".xml", ".js", ".rs") or PRIVATE.intersection(file.parts[4:]):
                        continue
                    path = str(file.relative_to(ROOT))
                    text = file.read_text()
                    if file.suffix == ".xml":
                        # Some inputs contain a second comment opener inside a comment.
                        text = re.sub(r"<!--.*?-->", lambda m: "\n" * m[0].count("\n"), text, flags=re.S)
                    contexts = parse(path, text) if file.suffix == ".xml" else []
                    if directory != "data":
                        script(path, text, contexts)
    for file in sorted(pathlib.Path("crates").glob("*/src/**/*.rs")):
        if not PRIVATE.intersection(file.parts) and not file.name.endswith("_tests.rs"):
            script(str(file), file.read_text(), [])
    by_group = collections.defaultdict(list)
    for grant, (group, role, decision, act) in grants.items():
        by_group[group].append((grant, role, decision, act))
    with open(sys.argv[1], "w", encoding="utf-8", newline="") as report:
        rows = csv.writer(report, delimiter="\t")
        rows.writerow(["batch", "identity", "path", "line", "caller", "kind", "mode", "target", "dynamic",
                       "action", "authenticate", "readOnly", "callerInheritable", "targetGrants"])
        for edge in sorted(edges):
            caller, name, dynamic = edge[4], edge[7], edge[8]
            attrs = definitions.get(name, ("?" if dynamic else action(name), "?", "?"))
            rows.writerow([*edge, *attrs, candidates(caller, True), candidates(name, False)])
    print(len(edges), "calls", len(definitions), "service definitions", len(grants), "grant records")
