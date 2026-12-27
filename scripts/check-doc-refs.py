#!/usr/bin/env python3
# This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
"""Checks what a document says of the code: that each file it names is there, that a line it gives is inside that file, and
that each name beside a file is in it. For the attack surface documents, which name hundreds of places (mr-boss
docs/security/Attack-Surface-Apps-BOSS.md); any Markdown file can be given.

    scripts/check-doc-refs.py runtime/components/addon/mr-boss/docs/security/Attack-Surface-Apps-BOSS.md

What it reads, all in backticks:
- a file, by its name or the end of its path (`Credit.js`, `account/Credit.js`, `mr-mantle/service/.../Credit.js`): some file
  tracked by the framework or a component has it, or the code names it in a string (one written while running);
- lines after it (`Credit.js:120-134`, `Credit.js:12, :40`, or `:40` alone for the file named last): inside the file;
- a name after it (`Credit.js` `evaluate`, `a` and `b`): the name is in the file, or in one of that name when there are
  several. A name after a comma may also be a permission, a status or another file's: it has to be somewhere in the code;
- a service (`verb#Noun`, `mantle.account.CreditServices.store#Policy`): one of that verb and noun is defined or called
  somewhere in the code.

Prefer the name to the lines: it goes stale less easily. The exit status is 1 when something is missing. It checks that a
name is there, not that the sentence about it is still true: that takes reading the code."""

import argparse
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
EXTENSIONS = "xml js mjs qvue rs json html md ftl sh py css toml txt kt java".split()
SKIPPED = ("docs/", "plans/", "plan/", "target/", "runtime/install/")
TOKEN = re.compile(r"`([^`\n]+)`")
FILE = re.compile(r"^((?:component://)?[\w./*\[\]-]*?[\w-]+(?:\.[\w-]+)*\.(?:%s))(?::(\d[\d,\s:–-]*))?$" % "|".join(EXTENSIONS))
LINES = re.compile(r"^:(\d[\d,\s:–-]*)$")
SERVICE = re.compile(r"^(?:[\w.]+\.)?([a-z]\w*)#([A-Z]\w*)$")
NAME = re.compile(r"^[A-Za-z_]\w*$")


def tracked():
    """Every file git tracks in the framework and in each component's own repository, by its base name."""
    places = {}
    repositories = [ROOT] + sorted(path.parent for path in ROOT.glob("runtime/components/*/*/.git"))
    for repository in repositories:
        listed = subprocess.run(["git", "-C", repository, "ls-files"], capture_output=True, text=True, check=True).stdout
        prefix = "" if repository == ROOT else str(repository.relative_to(ROOT)) + "/"
        for name in listed.splitlines():
            places.setdefault(name.rsplit("/", 1)[-1], []).append(prefix + name)
    return places


class Code:
    def __init__(self):
        self.places = tracked()
        self.texts = {}
        self._words = self._services = None
        self._made, self._beside = {}, {}

    def find(self, name):
        """The tracked files a document's file name may mean: its path's end, else its parts in order (a shortened path)."""
        name = name.removeprefix("component://")
        parts = name.split("/")
        found = self.places.get(parts[-1], [])
        exact = [path for path in found if path == name or path.endswith("/" + name)]
        if exact or len(parts) == 1:
            return exact
        shortened = []
        for path in found:
            rest = iter(path.split("/"))
            if all(any(part == other for other in rest) for part in parts if part not in ("...", "…")):
                shortened.append(path)
        return shortened

    def text(self, path):
        if path not in self.texts:
            try:
                self.texts[path] = (ROOT / path).read_text(encoding="utf-8", errors="replace")
            except OSError:
                self.texts[path] = ""
        return self.texts[path]

    def _read_all(self):
        self._words, self._services = set(), set()
        for paths in self.places.values():
            for path in paths:
                inside = re.sub(r"^runtime/components/[^/]+/[^/]+/", "", path)
                if inside.startswith(SKIPPED) or not path.endswith((".xml", ".js", ".qvue", ".rs", ".sh", ".json")):
                    continue
                text = self.text(path)
                self._words.update(re.findall(r"[A-Za-z_]\w*", text))
                self._services.update(re.findall(r"\b([a-z]\w*)#(?:[\w.]*\.)?([A-Z]\w*)", text))
                self._services.update(re.findall(r'<service\s[^>]*?verb="(\w+)"[^>]*?noun="(\w+)"', text))

    def made(self, name):
        """Whether the code names a file that is not tracked in a string: one written while running (`seal.json`), or a
        transition whose name ends as a file's does (`DocumentExport.json`)."""
        if self._words is None:
            self._read_all()
        name = name.rsplit("/", 1)[-1]
        if name not in self._made:
            quoted = re.compile(rf"""["'/]{re.escape(name)}["']""")
            self._made[name] = any(name in text and quoted.search(text) for text in self.texts.values())
        return self._made[name]

    def beside(self, name, path):
        """Whether the file at `path` has `name`."""
        if (name, path) not in self._beside:
            self._beside[name, path] = in_text(name, self.text(path))
        return self._beside[name, path]

    def word(self, name):
        if self._words is None:
            self._read_all()
        return name in self._words

    def service(self, verb, noun):
        if self._services is None:
            self._read_all()
        return (verb, noun) in self._services


def in_text(name, text):
    service = SERVICE.match(name)
    if service:
        verb, noun = service.groups()
        return f"{verb}#{noun}" in text or noun in text and bool(re.search(rf'verb="{verb}"[^>]*?noun="{noun}"', text))
    return name in text and bool(re.search(rf"(?<![\w]){re.escape(name)}(?![\w])", text))


def ranges(text):
    for part in re.split(r"[,\s:]+", text.strip()):
        if part:
            first, _, last = part.replace("–", "-").partition("-")
            yield int(first), int(last or first)


def check(document, code):
    problems, files, names, last = [], 0, 0, None
    for number, line in enumerate(document.read_text(encoding="utf-8").split("\n"), 1):
        if line.startswith("#"):
            last = None
        end, beside, strict = -1, None, False
        for token in TOKEN.finditer(line):
            value, between = token.group(1), line[end : token.start()] if end >= 0 else ""
            end = token.end()
            named, alone = FILE.match(value), LINES.match(value)

            def report(what):
                problems.append(f"{document}:{number}: {what}")

            if named or alone:
                lines = named.group(2) if named else alone.group(1)
                if named and "*" not in named.group(1):
                    files += 1
                    last = beside = (named.group(1), code.find(named.group(1)))
                    if not last[1] and not code.made(named.group(1)):
                        report(f"no file {named.group(1)}")
                elif alone:
                    beside = last
                strict = True
                if lines and not last:
                    report(f"{value}: no file is named before it")
                elif lines and last[1]:
                    longest = max(code.text(path).count("\n") + 1 for path in last[1])
                    for first, final in ranges(lines):
                        if first < 1 or final < first or final > longest:
                            report(f"{last[0]}:{first}-{final} is outside the file ({longest} lines)")
                continue
            service = SERVICE.match(value)
            if beside and between in (" ", " and ", ", ", ", and ") and (service or NAME.match(value)):
                names += 1
                strict = strict and "," not in between
                # a service is defined in XML, whatever script or screen it is named beside; its own check is below
                elsewhere = service and ("." in value or not beside[0].endswith(".xml"))
                if beside[1] and not elsewhere and not any(code.beside(value, path) for path in beside[1]):
                    if strict:
                        report(f"{value} is not in {beside[0]}")
                    elif not service and not code.word(value):
                        report(f"{value}, after {beside[0]}, is nowhere in the code")
            else:
                beside = None
            if service and "mantle." not in value.split("#")[1] and not code.service(*service.groups()):
                report(f"no service {value}")
    return problems, files, names


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("document", nargs="+", type=pathlib.Path)
    code, missing = Code(), 0
    for document in parser.parse_args().document:
        problems, files, names = check(document, code)
        missing += len(problems)
        print("\n".join(problems + [f"{document}: {files} files and {names} names beside them, {len(problems)} missing"]))
    sys.exit(1 if missing else 0)


if __name__ == "__main__":
    main()
