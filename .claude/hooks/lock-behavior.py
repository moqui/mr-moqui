#!/usr/bin/env python3
"""Claude Code PreToolUse hook that locks journey, surface, budget and CI files.

Refuses Edit/Write on test/journeys/**, test/surface/**, test/budget, ci.xml
and Bash commands containing `journey record`, `surface --write`, or `UPDATE_GOLDEN`.
"""

import json
import posixpath
import re
import sys

REFUSAL = "Locked: ask the user for approval of this journey or surface change."

LOCKED_PATH_RE = re.compile(
    r"(^|/)(test/journeys(/|$)|test/surface(/|$)|test/budget$|ci\.xml$)"
)

LOCKED_BASH_PATTERNS = [
    re.compile(r"\bjourney\s+record\b"),
    re.compile(r"\bsurface\b[^\n;|&]*--write\b"),
    re.compile(r"\bUPDATE_GOLDEN\b"),
]

EDIT_TOOLS = {"Edit", "Write", "MultiEdit", "NotebookEdit"}


def normalize_path(raw: str) -> str:
    path = raw.replace("\\", "/").strip()
    if not path:
        return ""
    norm = posixpath.normpath(path)
    return norm.lstrip("./")


def is_locked_path(path: str) -> bool:
    norm = normalize_path(path)
    return bool(norm and LOCKED_PATH_RE.search(norm))


def is_locked_bash(command: str) -> bool:
    return any(pattern.search(command) for pattern in LOCKED_BASH_PATTERNS)


def check_payload(payload: dict) -> bool:
    """Return True when the tool call must be refused."""
    tool = str(payload.get("tool_name") or "")
    tool_input = payload.get("tool_input") or {}
    if not isinstance(tool_input, dict):
        return False

    if tool in EDIT_TOOLS:
        for key in ("file_path", "notebook_path", "path"):
            value = tool_input.get(key)
            if isinstance(value, str) and is_locked_path(value):
                return True
        edits = tool_input.get("edits")
        if isinstance(edits, list):
            for item in edits:
                if isinstance(item, dict):
                    value = item.get("file_path") or item.get("path")
                    if isinstance(value, str) and is_locked_path(value):
                        return True
        return False

    if tool == "Bash":
        command = tool_input.get("command")
        if isinstance(command, str) and is_locked_bash(command):
            return True

    return False


def main() -> int:
    raw = sys.stdin.read()
    if not raw.strip():
        return 0
    try:
        payload = json.loads(raw)
    except json.JSONDecodeError:
        return 0
    if isinstance(payload, dict) and check_payload(payload):
        sys.stderr.write(REFUSAL + "\n")
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
