#!/usr/bin/env bash
# Refresh the Public Suffix List the vault's fill rules read (crates/moqui-vault/data/public_suffix_list.dat,
# plans/archive/Autofill-Tools.md §3.4; MPL-2.0, kept unmodified: plans/archive/License-Review.md, Data compiled into the
# binary). It comes from publicsuffix.org only, as the list asks, and replaces the file whole when it reads as the
# list (its MPL header and its ICANN section); the fill tests run after.
#   scripts/psl-update.sh            download, check and replace it, then run the fill tests
#   scripts/psl-update.sh --check    say the vendored version and the published one; changes nothing
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
file=$root/crates/moqui-vault/data/public_suffix_list.dat
url=https://publicsuffix.org/list/public_suffix_list.dat

version() { sed -n 's#^// VERSION: ##p' "$1" | head -1; }

tmp=$(mktemp)
trap 'rm -f "$tmp"' EXIT
curl -sSfL --max-time 60 -o "$tmp" "$url" || { echo "psl-update: could not download $url" >&2; exit 1; }
grep -q '^// This Source Code Form is subject to the terms of the Mozilla Public' "$tmp" &&
    grep -q '^// ===BEGIN ICANN DOMAINS===' "$tmp" &&
    grep -q '^// ===BEGIN PRIVATE DOMAINS===' "$tmp" || { echo "psl-update: $url did not read as the list" >&2; exit 1; }
if [ "${1:-}" = --check ]; then
    echo "vendored:  $(version "$file")"
    echo "published: $(version "$tmp")"
    exit 0
fi
if cmp -s "$tmp" "$file"; then
    echo "psl-update: up to date ($(version "$file"))"
    exit 0
fi
cp "$tmp" "$file"
echo "psl-update: $(version "$file"); running the fill tests"
cd "$root" && cargo test -p moqui-vault --features json fill
