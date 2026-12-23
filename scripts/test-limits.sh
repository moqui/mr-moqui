#!/usr/bin/env bash
# The limits on one client, from outside: ./moq test-limits picks the address and runs this.
#   scripts/test-limits.sh <moqui binary> <address> [--junit dir] [--out dir]
# Starts a scratch server (moqui test --serve) under runtime/conf/MoquiLimitTestConf.xml on a free port of the address,
# which must not be loopback (web protection exempts that), runs the proofs and specs of the limits against it, each a
# run of its own in an order where one that gets the client limited or banned does not reach the next, and stops the
# server and removes what it made however this ends. The results (each run's console output is shown) and the server's
# log go to --out, by default target/test-limits, emptied first.
set -o pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd -P)
cd "$ROOT" || exit 1

moqui=${1:?the moqui binary}
address=${2:?the address to serve on}
shift 2
junit=
out=
while [ $# -gt 0 ]; do
    case $1 in
        --junit) junit=${2:?--junit needs a directory} ;;
        --out) out=${2:?--out needs a directory} ;;
        *) echo "test-limits: unknown argument $1" >&2; exit 1 ;;
    esac
    shift 2
done
if [ -z "$out" ]; then
    out=$ROOT/target/test-limits
    rm -rf "$out"
fi
mkdir -p "$out" || exit 1

work=
server=
# The command this script waits for: in the background, since bash runs a trap only when a foreground command has ended.
child=

# stop <pid> <seconds>: TERM, and KILL when it is still there after the seconds.
stop() {
    local waited=0
    kill "$1" 2>/dev/null
    while kill -0 "$1" 2>/dev/null && [ $waited -lt $(($2 * 5)) ]; do
        sleep 0.2
        waited=$((waited + 1))
    done
    if kill -0 "$1" 2>/dev/null; then
        echo "test-limits: process $1 did not stop in $2 seconds, killing it" >&2
        kill -KILL "$1" 2>/dev/null
    fi
    wait "$1" 2>/dev/null
}

# The server stops when its standard input closes, so it stops too when this script is killed outright.
cleanup() {
    trap '' INT TERM HUP
    [ -z "$child" ] || stop "$child" 3
    exec 8>&-
    if [ -n "$server" ]; then
        local waited=0 scratch pid
        while kill -0 "$server" 2>/dev/null && [ $waited -lt 100 ]; do
            sleep 0.2
            waited=$((waited + 1))
        done
        stop "$server" 10
        # a server that was killed left its scratch runtime, with its Postgres running
        for scratch in "${MOQUI_RUNTIME:-$ROOT/runtime}/tmp/mt-$server-"*; do
            [ -d "$scratch" ] || continue
            pid=$(head -n 1 "$scratch/db/embedded/data/postmaster.pid" 2>/dev/null)
            case $pid in '' | *[!0-9]*) ;; *) kill -QUIT "$pid" 2>/dev/null && sleep 1 ;; esac
            rm -rf "$scratch"
        done
    fi
    [ -z "$work" ] || rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP

# wait_for <command...>: runs it, and a signal to this script ends the wait at once. Its exit status.
wait_for() {
    local status
    "$@" 8>&- &
    child=$!
    wait "$child"
    status=$?
    child=
    return $status
}

work=$(mktemp -d "${TMPDIR:-/tmp}/moq-limits.XXXXXX") || exit 1
mkfifo "$work/stdin" || exit 1
exec 8<>"$work/stdin"
echo "Starting the server on $address (log in $out/server.log)"
MOQUI_CONF=conf/MoquiLimitTestConf.xml "$moqui" test framework --spec ClientFixtures --db snapshot \
    --serve "$address:0" --ready-file "$work/ready" <"$work/stdin" >"$out/server.log" 2>&1 8>&- &
server=$!
waited=0
while [ ! -s "$work/ready" ]; do
    if ! kill -0 "$server" 2>/dev/null || [ $waited -ge 900 ]; then
        echo "test-limits: the server did not start; the end of its log:" >&2
        tail -n 20 "$out/server.log" >&2
        exit 1
    fi
    wait_for sleep 1
    waited=$((waited + 1))
done
url=$(head -n 1 "$work/ready")

failed=
# run <name> <test-client arguments...>: a run against the server. A skipped feature fails it: each is here because it
# can run here.
run() {
    local name=$1
    local -a report
    shift
    report=(--out "$out/$name")
    [ -z "$junit" ] || report+=(--junit "$junit/$name")
    printf '\n-- %s\n' "$name"
    wait_for "$moqui" test-client framework --server "$url" --allow-http --fail-on-skip "${report[@]}" "$@" ||
        failed="$failed $name"
}
# The limit of all requests is 50 a second with a burst of 500: ten seconds after a flood the client has its burst back.
recover() {
    wait_for sleep 11
}

# The proofs run as they do against any deployment (the deployment profile, their opt-in params), as docs/security/
# proofs/Certifier-Guide.md has them. A few requests first:
run status --proofs --spec V13Configuration --feature 'v5.0.0-13.4.5: the status'
# the tarpits, before the sign-in limit is spent: these sign in three times
run tarpits --acceptance --spec SecurityTarpit
run requests --proofs --spec V2Validation --feature v5.0.0-2.4.1 --param flood=yes
recover
run forwarded --proofs --spec V15SecureCoding --feature 'v5.0.0-15.3.4: a burst' --param flood=yes
recover
# ten of the twenty failures the ban counts, then the rest of the limits, whose last feature is the ban
run sign-ins --proofs --spec V6Authentication --feature v5.0.0-6.3.1 --param bruteForce=yes
run client --spec ClientLimits --param limits=yes

if [ -n "$failed" ]; then
    printf '\ntest-limits: failed:%s (output in %s)\n' "$failed" "$out" >&2
    exit 1
fi
printf '\ntest-limits: every limit held (output in %s)\n' "$out"
