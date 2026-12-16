"""The check the rehearsal scripts make of the moqui they are given: it must be this checkout's, of its version and
built after its last Rust change, or the evidence would be of another build. MOQUI_ALLOW_STALE_BINARY=1 lets an older
one run with a warning (never in release-test)."""

import os
import re
import subprocess
import sys
from pathlib import Path

# Where a change needs a new build: the workspace's crates and the components' native crates.
SOURCES = ("crates", "runtime/components")
SKIP = {"target", "node_modules", ".git", "libs"}


def newest_source(root):
    newest, name = 0.0, None
    for top in SOURCES:
        for base, dirs, files in os.walk(root / top):
            dirs[:] = [d for d in dirs if d not in SKIP]
            for file in files:
                if file.endswith(".rs") or file in ("Cargo.toml", "Cargo.lock"):
                    path = os.path.join(base, file)
                    mtime = os.stat(path).st_mtime
                    if mtime > newest:
                        newest, name = mtime, path
    for file in ("Cargo.toml", "Cargo.lock"):
        path = root / file
        if path.exists() and path.stat().st_mtime > newest:
            newest, name = path.stat().st_mtime, str(path)
    return newest, name


def check(binary, root=None):
    """Exit with the reason when `binary` is not a build of this checkout as it is."""
    root = Path(root or Path.cwd())
    text = (root / "Cargo.toml").read_text()
    section = text[text.index("[workspace.package]"):]
    version = re.search(r'^version\s*=\s*"([^"]+)"', section, re.M).group(1)
    shown = subprocess.run([binary, "version"], capture_output=True, text=True).stdout.strip()
    if not shown.startswith(f"moqui {version} "):
        sys.exit(f"STALE BINARY: {binary} is {shown.split(':')[0] or 'not a moqui'}, this checkout is {version}")
    newest, name = newest_source(root)
    if newest > Path(binary).stat().st_mtime:
        message = f"STALE BINARY: {binary} is older than {os.path.relpath(name, root)}: build it again"
        if os.environ.get("MOQUI_ALLOW_STALE_BINARY") == "1":
            print("WARNING: " + message + " (MOQUI_ALLOW_STALE_BINARY=1)", flush=True)
        else:
            sys.exit(message)
