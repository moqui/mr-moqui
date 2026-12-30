#!/usr/bin/env python3
"""Check deploy/helm/moqui/versions.yaml: fields, licenses, exceptions and digests (deploy/README.md, Pins and licenses).

    scripts/check-versions.py              check the file; a pending digest is a warning
    scripts/check-versions.py --release    also fail on a pending digest
    scripts/check-versions.py --self-test  check that each bad fixture fails and the good one passes

The allowed licenses are [licenses].allow in deny.toml, the same list the Rust graph uses. A license outside it needs
an exception in the file that names the same license and allows every use of the pin. A lab exception never covers
production. Exit 0 when the file passes, 1 when it fails.
"""

import re
import sys
import tomllib
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parent.parent
VERSIONS = ROOT / "deploy/helm/moqui/versions.yaml"
DENY = ROOT / "deny.toml"
USES = {"lab", "build", "production"}
CLASSES = {"weak-copyleft", "run-only"}
DIGEST = re.compile(r"^sha256:[0-9a-f]{64}$")
TOKEN = re.compile(r"\(|\)|[A-Za-z0-9.+:-]+")


def allowed_licenses(deny_path=DENY):
    with open(deny_path, "rb") as f:
        return set(tomllib.load(f)["licenses"]["allow"])


def spdx_allowed(expr, allow):
    """True when the SPDX expression is satisfied by the allow list: every AND branch, one OR branch."""
    tokens = TOKEN.findall(expr)
    pos = 0

    def peek():
        return tokens[pos] if pos < len(tokens) else None

    def take():
        nonlocal pos
        pos += 1
        return tokens[pos - 1]

    def primary():
        t = take()
        if t == "(":
            v = disjunction()
            if take() != ")":
                raise ValueError(f"unbalanced parentheses in {expr!r}")
            return v
        if t in ("AND", "OR", "WITH", ")"):
            raise ValueError(f"unexpected {t} in {expr!r}")
        if peek() == "WITH":
            take()
            exc = take()
            return f"{t} WITH {exc}" in allow
        return t in allow

    def conjunction():
        v = primary()
        while peek() == "AND":
            take()
            v = primary() and v
        return v

    def disjunction():
        v = conjunction()
        while peek() == "OR":
            take()
            v = conjunction() or v
        return v

    if not tokens:
        raise ValueError("empty license")
    v = disjunction()
    if pos != len(tokens):
        raise ValueError(f"trailing tokens in {expr!r}")
    return v


def check(doc, allow, release=False):
    """Return (errors, warnings) for one parsed versions document."""
    errors, warnings = [], []
    if not isinstance(doc, dict) or doc.get("schema") != 1:
        return ["schema: must be 1"], warnings

    exceptions = {}
    for i, e in enumerate(doc.get("exceptions") or []):
        where = f"exceptions[{i}]"
        for field in ("id", "class", "license", "use", "owner", "why"):
            if not e.get(field):
                errors.append(f"{where}: missing {field}")
        if e.get("class") and e["class"] not in CLASSES:
            errors.append(f"{where}: class {e['class']!r} is not one of {sorted(CLASSES)}")
        bad_use = set(e.get("use") or []) - USES
        if bad_use:
            errors.append(f"{where}: unknown use {sorted(bad_use)}")
        if e.get("id") in exceptions:
            errors.append(f"{where}: duplicate id {e['id']!r}")
        if e.get("id"):
            exceptions[e["id"]] = e

    names, used_exceptions = set(), set()
    for i, p in enumerate(doc.get("pins") or []):
        name = p.get("name") or f"pins[{i}]"
        for field in ("name", "version", "license", "owner", "use"):
            if not p.get(field):
                errors.append(f"{name}: missing {field}")
        if p.get("name") in names:
            errors.append(f"{name}: duplicate name")
        names.add(p.get("name"))
        uses = set(p.get("use") or [])
        if uses - USES:
            errors.append(f"{name}: unknown use {sorted(uses - USES)}")

        digest, status = p.get("digest"), p.get("status")
        if digest is not None:
            if status is not None:
                errors.append(f"{name}: has a digest and a status; drop status when the digest is locked")
            if not DIGEST.match(str(digest)):
                errors.append(f"{name}: digest {digest!r} is not sha256:<64 hex>")
        elif status == "pending":
            (errors if release else warnings).append(f"{name}: digest pending")
        else:
            errors.append(f"{name}: no digest and no status: pending")
        if p.get("image") and digest is None and status != "pending":
            errors.append(f"{name}: an image needs a digest")

        license_ = p.get("license")
        if not license_:
            continue
        try:
            ok = spdx_allowed(license_, allow)
        except ValueError as err:
            errors.append(f"{name}: {err}")
            continue
        exc_id = p.get("exception")
        if ok:
            if exc_id:
                errors.append(f"{name}: license {license_!r} is allowed; drop exception {exc_id!r}")
            continue
        if not exc_id:
            errors.append(f"{name}: license {license_!r} is not allowed and names no exception")
            continue
        exc = exceptions.get(exc_id)
        if not exc:
            errors.append(f"{name}: exception {exc_id!r} does not exist")
            continue
        used_exceptions.add(exc_id)
        if exc.get("license") != license_:
            errors.append(f"{name}: license {license_!r} differs from exception {exc_id!r} ({exc.get('license')!r})")
        outside = uses - set(exc.get("use") or [])
        if outside:
            errors.append(f"{name}: use {sorted(outside)} is outside exception {exc_id!r}")

    for exc_id in exceptions.keys() - used_exceptions:
        warnings.append(f"exception {exc_id!r} has no pin")
    return errors, warnings


GOOD = """
schema: 1
exceptions:
  - {id: lab-mpl, class: weak-copyleft, license: MPL-2.0, use: [lab], owner: platform, why: fixture}
pins:
  - {name: a, version: "1", license: Apache-2.0, owner: platform, use: [production], digest: "sha256:%s"}
  - {name: b, version: "1", license: MPL-2.0, exception: lab-mpl, owner: platform, use: [lab], status: pending}
  - {name: c, version: "1", license: (GPL-2.0-only OR MIT), owner: platform, use: [lab], status: pending}
""" % ("0" * 64)

# DEP-01 build fixtures: each must fail with the given text in an error.
BAD = {
    "GPL with no exception": ("- {name: g, version: '1', license: GPL-2.0-only, owner: p, use: [lab], status: pending}",
                              "not allowed and names no exception"),
    "lab exception used in production": (
        "- {name: g, version: '1', license: MPL-2.0, exception: lab-mpl, owner: p, use: [production], status: pending}",
        "outside exception"),
    "exception license differs": (
        "- {name: g, version: '1', license: GPL-3.0-only, exception: lab-mpl, owner: p, use: [lab], status: pending}",
        "differs from exception"),
    "AND with one excluded branch": (
        "- {name: g, version: '1', license: MIT AND AGPL-3.0-only, owner: p, use: [lab], status: pending}",
        "not allowed"),
    "unknown exception": (
        "- {name: g, version: '1', license: SSPL-1.0, exception: nope, owner: p, use: [lab], status: pending}",
        "does not exist"),
    "missing owner": ("- {name: g, version: '1', license: MIT, use: [lab], status: pending}", "missing owner"),
    "bad digest": ("- {name: g, version: '1', license: MIT, owner: p, use: [lab], digest: sha256:abc}", "is not sha256"),
    "no digest and not pending": ("- {name: g, version: '1', license: MIT, owner: p, use: [lab]}", "no digest"),
    "duplicate name": ("- {name: a, version: '2', license: MIT, owner: p, use: [lab], status: pending}", "duplicate"),
    "unknown use": ("- {name: g, version: '1', license: MIT, owner: p, use: [desktop], status: pending}", "unknown use"),
}


def self_test(allow):
    failures = []
    errors, _ = check(yaml.safe_load(GOOD), allow)
    if errors:
        failures.append(f"good fixture failed: {errors}")
    errors, _ = check(yaml.safe_load(GOOD), allow, release=True)
    if not any("digest pending" in e for e in errors):
        failures.append("release mode accepted a pending digest")
    for label, (pin, want) in BAD.items():
        errors, _ = check(yaml.safe_load(GOOD + "  " + pin + "\n"), allow)
        if not any(want in e for e in errors):
            failures.append(f"{label}: wanted an error with {want!r}, got {errors}")
    for f in failures:
        print(f"check-versions self-test: {f}", file=sys.stderr)
    print(f"check-versions self-test: {len(BAD) + 2 - len(failures)}/{len(BAD) + 2} passed")
    return 1 if failures else 0


def main(argv):
    allow = allowed_licenses()
    if "--self-test" in argv:
        return self_test(allow)
    with open(VERSIONS) as f:
        doc = yaml.safe_load(f)
    errors, warnings = check(doc, allow, release="--release" in argv)
    for w in warnings:
        print(f"check-versions: warning: {w}", file=sys.stderr)
    for e in errors:
        print(f"check-versions: {e}", file=sys.stderr)
    pins = len(doc.get("pins") or [])
    print(f"check-versions: {pins} pins, {len(errors)} errors, {len(warnings)} warnings")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
