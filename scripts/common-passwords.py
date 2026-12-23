#!/usr/bin/env python3
"""Make crates/moqui-core/data/common_passwords.bin, the common and breached passwords a new password may not be
(crates/moqui-core/src/user/screen.rs), from the list it was made of:

    100k-most-used-passwords-NCSC.txt of github.com/danielmiessler/SecLists (Passwords/Common-Credentials), MIT
    (common_passwords.LICENSE beside the file): the UK NCSC's 100,000 most used passwords of Have I Been Pwned.

    scripts/common-passwords.py <the list>

Each entry of 8 characters or more, lower-cased, is kept as the first 5 bytes of its SHA-256, sorted and once each: no
readable password is in the repository. A shorter one is refused by its length. Another list, or a new version of this
one, needs its SHA-256 here and the count in screen.rs."""
import hashlib
import pathlib
import sys

LIST_SHA256 = "c2e5696882c603b76bb67a47ee970897e5a76fc4c3f5547abe3d0ca340c576e0"
MIN_LENGTH = 8
HASH_BYTES = 5

if len(sys.argv) != 2:
    sys.exit(__doc__)
data = pathlib.Path(sys.argv[1]).read_bytes()
if hashlib.sha256(data).hexdigest() != LIST_SHA256:
    sys.exit("common-passwords: not the list this was written for (its SHA-256 differs)")
entries = (line.rstrip("\r") for line in data.decode("utf-8").split("\n"))
hashes = sorted({
    hashlib.sha256(entry.lower().encode("utf-8")).digest()[:HASH_BYTES] for entry in entries if len(entry) >= MIN_LENGTH
})
out = pathlib.Path(__file__).resolve().parent.parent / "crates/moqui-core/data/common_passwords.bin"
out.write_bytes(b"".join(hashes))
print(f"{out}: {len(hashes)} entries, {len(hashes) * HASH_BYTES} bytes")
