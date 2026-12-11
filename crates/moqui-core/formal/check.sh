#!/usr/bin/env bash
# Model-check the durable service models with TLC (README.md in this directory).
#
#   crates/moqui-core/formal/check.sh
#
# Each line of the table is a model, its configuration and the outcome it must have: pass, or a named invariant that
# must be violated (a witness that TLC reached that case, or proof that a removed check matters).
# TLC runs in a user scope capped at FORMAL_MEMORY (1G), with a 512 MiB heap and two workers.
set -euo pipefail

if [[ -z "${FORMAL_SCOPED:-}" ]] && command -v systemd-run >/dev/null; then
    export FORMAL_SCOPED=1
    exec systemd-run --user --scope --quiet -p MemoryMax="${FORMAL_MEMORY:-1G}" -p TasksMax=128 -- nice -n 10 "$0" "$@"
fi

here="$(cd "$(dirname "$0")" && pwd)"
version=1.7.4
sha256=936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88
jar="${TLA2TOOLS:-${XDG_CACHE_HOME:-$HOME/.cache}/moqui-formal/tla2tools-$version.jar}"
if [[ ! -f "$jar" ]]; then
    mkdir -p "$(dirname "$jar")"
    curl -sSLf -o "$jar.part" "https://github.com/tlaplus/tlaplus/releases/download/v$version/tla2tools.jar"
    mv "$jar.part" "$jar"
fi
echo "$sha256  $jar" | sha256sum -c --quiet - || { echo "formal: $jar does not match the pinned sha256" >&2; exit 1; }

table="
Lease Lease pass
Lease Lease-unfenced NoStaleCommit
Lease Lease-takeover NoTakeover
Lease Lease-refusal NoRefusal
DurableStep DurableStep pass
DurableStep DurableStep-nodedup pass
DurableStep DurableStep-stuck NeverStuck
DurableStep DurableStep-duplicate NeverDuplicateDelivery
DurableStep DurableStep-done NeverDone
"

work="$(mktemp -d "$(dirname "$jar")/run.XXXXXX")"
trap 'rm -rf "$work"' EXIT
failed=0
while read -r model cfg want; do
    [[ -n "$model" ]] || continue
    log="$work/$cfg.log"
    set +e
    java -Xmx512m -XX:+UseSerialGC -cp "$jar" tlc2.TLC -workers 2 -deadlock -metadir "$work/$cfg" \
        -config "$here/$cfg.cfg" "$here/$model.tla" >"$log" 2>&1
    set -e
    states="$(grep -oE '[0-9,]+ distinct states found' "$log" | head -1 | cut -d' ' -f1)"
    if [[ "$want" == pass ]]; then
        if grep -q 'Model checking completed. No error has been found.' "$log"; then
            echo "ok    $cfg: no error, ${states:-?} distinct states"
        else
            echo "FAIL  $cfg: expected no error"; sed -n '1,60p' "$log"; failed=1
        fi
    elif grep -q "Invariant $want is violated" "$log"; then
        echo "ok    $cfg: $want violated as expected"
    else
        echo "FAIL  $cfg: expected $want to be violated"; sed -n '1,60p' "$log"; failed=1
    fi
done <<<"$table"
exit "$failed"
