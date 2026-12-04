#!/usr/bin/env bash
# A restore drill (docs/Run-Deploy.md, "A restore drill"): dump an instance's two databases as the nightly backup does,
# restore the dumps into an empty second runtime with moqui load-save, and check there what the first one had.
#
#   scripts/restore-drill.sh [component] [source-spec] [check-spec]
#
# Defaults: mr-pass RestoreDrillSource RestoreDrillCheck (Smithy: a db repository, an issue, a forum topic and a run
# with its stored log). The source spec runs on a fresh scratch runtime, kept, whose databases moqui save-db then dumps;
# the check spec runs on the second runtime (--db existing), whose cluster load-save made from nothing. Both runtimes have no .env, so their field-encryption key is the same: on a real server
# keep runtime/.env (moqui_conf__entity_facade__crypt_pass) with the backups, or the restored encrypted fields do not
# read. The second runtime and the dumps are removed at the end unless KEEP=1.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
component="${1:-mr-pass}"
source_spec="${2:-RestoreDrillSource}"
check_spec="${3:-RestoreDrillCheck}"
moqui="$root/target/release/moqui"
[[ -x "$moqui" ]] || { echo "restore-drill: build first (./moq build): no $moqui" >&2; exit 1; }

# under /tmp with a short name, as a scratch runtime is: Postgres's unix socket path under it must stay below 108 bytes
work="$(mktemp -d /tmp/mrd.XXXXXX)"
cleanup() {
    if [[ "${KEEP:-}" == 1 ]]; then
        echo "restore-drill: kept $work"
        return
    fi
    # the second runtime's postmaster is stopped by load-save and by the test run; the directory goes
    rm -rf "$work"
}
trap cleanup EXIT

echo "== 1. the source instance: a kept scratch runtime with the records, then its two databases dumped"
mkdir -p "$work/backup"
(cd "$root" && "$moqui" test "$component" --acceptance --spec "$source_spec" --keep) 2>&1 | tee "$work/source.log"
source_runtime="$(grep -o 'Loading the test database[^/]* in /[^ ]*' "$work/source.log" | head -1 | sed 's/.* in //')"
[[ -n "$source_runtime" && -d "$source_runtime" ]] || { echo "restore-drill: the source's scratch runtime was not found" >&2; exit 1; }
# pg_dump in custom format of the moqui database, and of the content database beside it, as backup#EmbeddedDatabase
# writes them each night; the job's own service skips in a test process, which has no embedded cluster of its own
dump="$work/backup/moqui-drill-d.dump"
(cd "$root" && MOQUI_RUNTIME="$source_runtime" "$moqui" save-db "$source_runtime/db/embedded" "$dump")
# its seal (a test runtime's dev seal: the root key in its own file, with the SecretValue data key and the field-encryption
# key) and .env go with the dumps, as a real server's recovery bundle must: without them the restored secrets do not read
mkdir -p "$work/keys"
[[ -f "$source_runtime/db/seal.json" ]] && cp "$source_runtime/db/seal.json" "$work/keys/seal.json"
[[ -f "$source_runtime/.env" ]] && cp "$source_runtime/.env" "$work/keys/.env"
rm -rf "$source_runtime"
[[ -f "$dump" ]] || { echo "restore-drill: no dump was written in $work/backup" >&2; exit 1; }
echo "restore-drill: restoring $(basename "$dump") and the content dump beside it"
ls -l "$work/backup"

echo "== 2. the second instance: an empty runtime, restored with load-save"
second="$work/runtime"
mkdir -p "$second/db"
[[ -f "$work/keys/seal.json" ]] && cp "$work/keys/seal.json" "$second/db/seal.json"
[[ -f "$work/keys/.env" ]] && cp "$work/keys/.env" "$second/.env"
cp -R "$root/runtime/conf" "$second/conf"
ln -s "$root/runtime/components" "$second/components"
# the Postgres install it shares, when this runtime has one of its own (else the shared runtime's)
if [[ -d "$root/runtime/install" ]]; then ln -s "$root/runtime/install" "$second/install"; fi
(cd "$root" && MOQUI_RUNTIME="$second" "$moqui" load-save "$second/db/embedded" "$dump")

echo "== 3. the check, on the restored database"
(cd "$root" && MOQUI_RUNTIME="$second" "$moqui" test "$component" --acceptance --spec "$check_spec" --db existing)
echo "restore-drill: the restored instance has what the source had"
