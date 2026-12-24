#!/usr/bin/env bash
# The limits on one client, from outside: ./moq test-limits picks the address and runs this.
#   scripts/test-limits.sh <moqui binary> <IPv4 address> [--junit dir] [--out dir]
# Starts a scratch server (moqui test --serve) under runtime/conf/MoquiLimitTestConf.xml on a free port of the address,
# which must not be loopback for the limits to count (web protection exempts that), runs the proofs and specs of the
# limits against it, each a run of its own in an order where one that gets the client limited or banned does not reach
# the next, and stops the server and removes what it made however this ends. The results (each run's console output is
# shown) and the server's log go to --out, by default target/test-limits, emptied first.
#
# The server has users with known passwords, one of them an administrator, so it answers this machine alone: a
# client-rule closes every connection that does not come from the address it serves on, and nothing runs until that has
# been seen to hold. The conf denies every address by itself, so a server this script did not start is closed to all.
set -o pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd -P)
cd "$ROOT" || exit 1

fail() {
    echo "test-limits: $*" >&2
    exit 1
}

moqui=${1:?the moqui binary}
address=${2:?the address to serve on}
shift 2
# one IPv4 address in its plain form: never a wildcard, however it is spelled (0.0.0.0, ::, *, 0, 0x0)
octet='(0|[1-9][0-9]?|1[0-9][0-9]|2[0-4][0-9]|25[0-5])'
[[ $address =~ ^$octet\.$octet\.$octet\.$octet$ ]] || fail "$address is not an IPv4 address"
case $address in
    0.* | 22[4-9].* | 23[0-9].* | 24[0-9].* | 25[0-5].*) fail "$address is not the address of one machine" ;;
esac
junit=
out=
while [ $# -gt 0 ]; do
    case $1 in
        --junit) junit=${2:?--junit needs a directory} ;;
        --out) out=${2:?--out needs a directory} ;;
        *) fail "unknown argument $1" ;;
    esac
    shift 2
done
command -v curl >/dev/null 2>&1 || fail "needs curl"
if [ -z "$out" ]; then
    out=$ROOT/target/test-limits
    rm -rf "$out"
fi
mkdir -p "$out" || exit 1

work=
server=
# The command this script waits for: in the background, since bash runs a trap only when a foreground command has ended.
child=

# running <pid>: a job of this shell that has not ended. The process id alone may be another program's by then.
running() {
    case " $(jobs -pr | tr '\n' ' ') " in *" $1 "*) return 0 ;; *) return 1 ;; esac
}

# ended <pid> <seconds>: waits that long for it to end.
ended() {
    local waited=0
    while running "$1"; do
        [ $waited -lt $(($2 * 5)) ] || return 1
        sleep 0.2
        waited=$((waited + 1))
    done
}

# stop <pid> <seconds>: TERM, and KILL when it is still there after the seconds, which is the status 1.
stop() {
    local status=0
    running "$1" && kill "$1" 2>/dev/null
    if ! ended "$1" "$2"; then
        echo "test-limits: process $1 did not stop in $2 seconds, killing it" >&2
        kill -KILL "$1" 2>/dev/null
        status=1
    fi
    wait "$1" 2>/dev/null
    return $status
}

# A server that was killed left its scratch runtime, with its Postgres running: only then, only what names this server,
# and not what was marked to be kept.
sweep() {
    local scratch pid
    for scratch in "${MOQUI_RUNTIME:-$ROOT/runtime}/tmp/mt-$1-"*; do
        [ -d "$scratch" ] && [ ! -e "$scratch/.moqui-test-keep" ] || continue
        pid=$(head -n 1 "$scratch/db/embedded/data/postmaster.pid" 2>/dev/null)
        case $pid in
            '' | *[!0-9]*) ;;
            *)
                case $(ps -o command= -p "$pid" 2>/dev/null) in
                    *"/${scratch##*/}/"*) kill -QUIT "$pid" 2>/dev/null && sleep 1 ;;
                esac
                ;;
        esac
        rm -rf "$scratch"
    done
}

# The server stops when its standard input closes, so it stops too when this script is killed outright.
cleanup() {
    trap '' INT TERM HUP
    [ -z "$child" ] || stop "$child" 3
    exec 8>&-
    if [ -n "$server" ]; then
        ended "$server" 20 || stop "$server" 10 || sweep "$server"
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

# Every IPv4 range but the address: for each of its bits, the range that shares the bits before it and not it. On
# loopback, where this script is tried without a network, test-client gives each spec an address of 127.1.0.0/16
# (docs/dev/JS-Test-Client.md), which is let in too.
others() {
    local a b c d number bit base range list=
    IFS=. read -r a b c d <<<"$address"
    number=$(((a << 24) | (b << 16) | (c << 8) | d))
    for ((bit = 1; bit <= 32; bit++)); do
        base=$(((number ^ (1 << (32 - bit))) & ~((1 << (32 - bit)) - 1) & 0xffffffff))
        range=$((base >> 24)).$(((base >> 16) & 255)).$(((base >> 8) & 255)).$((base & 255))/$bit
        case $address/$range in 127.*/127.1.0.0/16) continue ;; esac
        list=$list$range,
    done
    printf '%s::/0' "$list"
}

work=$(mktemp -d "${TMPDIR:-/tmp}/moq-limits.XXXXXX") || exit 1
mkfifo "$work/stdin" || exit 1
exec 8<>"$work/stdin"
echo "Starting the server on $address (log in $out/server.log)"
MOQUI_CONF=conf/MoquiLimitTestConf.xml \
    moqui_conf__webapp_list__webapp__WEBROOT__web_protection__client_rule__OTHERS__cidr=$(others) \
    "$moqui" test framework --spec ClientFixtures --db snapshot \
    --serve "$address:0" --ready-file "$work/ready" <"$work/stdin" >"$out/server.log" 2>&1 8>&- &
server=$!
waited=0
while [ ! -s "$work/ready" ]; do
    if ! running "$server" || [ $waited -ge 900 ]; then
        echo "test-limits: the server did not start; the end of its log:" >&2
        tail -n 20 "$out/server.log" >&2
        exit 1
    fi
    wait_for sleep 1
    waited=$((waited + 1))
done
url=$(head -n 1 "$work/ready")

# The addresses of this machine to try as an outsider: loopback's, then those of its interfaces.
own_addresses() {
    echo 127.0.0.1
    echo 127.0.0.2
    { ifconfig 2>/dev/null || ip -4 -o addr show 2>/dev/null; } | sed -n 's/.*inet \(addr:\)\{0,1\}\([0-9.]*\).*/\2/p'
}

# The server answers this machine by its own address, and closes a connection from any other before it reads it. Both
# are tried before anything runs: a connection of each of this machine's other addresses must be made (time_connect)
# and end with no answer (curl's 52, 55 or 56).
check_closed() {
    local source status answer refused=
    answer=$(curl -q --noproxy '*' -s -o /dev/null -m 10 -w '%{http_code}' "$url/Login")
    [ "$answer" = 200 ] || fail "the server does not answer this machine ($url/Login: $answer)"
    for source in $(own_addresses | sort -u); do
        [ "$source" != "$address" ] || continue
        answer=$(curl -q --noproxy '*' -s -o /dev/null -m 5 --interface "$source" -w '%{http_code} %{local_ip} %{time_connect}' "$url/Login")
        status=$?
        case $answer in *' 0' | *' 0.000000') continue ;; esac # no connection from this address: it shows nothing
        case $status/$answer in
            52/"000 $source "* | 55/"000 $source "* | 56/"000 $source "*) refused="$refused $source" ;;
            *) fail "a client at $source was not refused (curl exit $status: $answer), so the server is open to others: stopping" ;;
        esac
    done
    [ -n "$refused" ] || fail "no other address of this machine reaches the server, so nothing shows that it is closed to others: stopping"
    echo "The server answers $address and closed the connections from$refused"
}
check_closed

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
