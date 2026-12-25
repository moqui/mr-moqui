#!/usr/bin/env bash
# Host sessions as another OS account, live (plans/archive/Terminal-Fancy2.md §4.6), in a throw-away Linux container so this
# machine's sudoers and accounts are left alone. On the host it builds the moqui binary and the host's `it` test binary,
# then runs an Ubuntu container of this host's release with the repository mounted at its own path. Inside, as root, it
# makes the server's user (`srv`, this host's uid, so the mounted target/ stays writable and the embedded Postgres does
# not run as root), the group `moqui-term` and the account `runas1` in it, installs a copy of the binary only root can
# change, and writes the sudoers file and /etc/moqui/run-as.conf from `moqui term-exec --print-setup`. It then checks
# that term-exec refuses a binary the server's user could replace, and runs the opt-in test
# termws::a_host_session_runs_as_another_account as `srv`.
#   scripts/test-runas-docker.sh [image]      (default ubuntu:<this host's VERSION_ID>, else ubuntu:latest)
set -euo pipefail

SAFE=/usr/local/libexec/moqui/moqui
ACCOUNT=runas1
TEST=termws::a_host_session_runs_as_another_account

if [ "${1:-}" = "--inside" ]; then
    : "${HOST_UID:?}" "${MOQUI_BIN:?}" "${IT_BIN:?}"
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -qq >/dev/null
    # sudo, and what the embedded Postgres links that a base image lacks (libxml2's package is named by its soname),
    # and the time zones it reads. No compiler: where the system has only libxml2.so.16 the binary carries the
    # libxml2.so.2 shim (moqui-drivers' xmlshim), so this also checks that a host without gcc starts the cluster.
    xml=$(apt-cache search --names-only '^libxml2-[0-9]+$' | awk '{print $1}' | sort -V | tail -1)
    apt-get install -y -qq --no-install-recommends sudo libgssapi-krb5-2 "${xml:-libxml2}" tzdata >/dev/null
    # the image's own user of that uid (ubuntu) gives way to the server's
    existing=$(getent passwd "$HOST_UID" | cut -d: -f1 || true)
    if [ -n "$existing" ]; then userdel -r "$existing" >/dev/null 2>&1 || userdel "$existing"; fi
    useradd -u "$HOST_UID" -m -s /bin/bash srv
    groupadd moqui-term
    useradd -m -s /bin/bash -G moqui-term "$ACCOUNT"

    install -d -o root -g root -m 0755 "$(dirname "$SAFE")"
    install -o root -g root -m 0755 "$MOQUI_BIN" "$SAFE"
    setup=$(sudo -u srv env USER=srv "$SAFE" term-exec --print-setup)
    if grep -q 'install -o root' <<<"$setup"; then
        echo "FAIL: --print-setup asks for a copy of a binary that is already safe:" >&2
        echo "$setup" >&2
        exit 1
    fi
    awk '/^# \/etc\/moqui\/run-as.conf/ {exit} {print}' <<<"$setup" >/etc/sudoers.d/moqui-term
    chmod 0440 /etc/sudoers.d/moqui-term
    visudo -cf /etc/sudoers.d/moqui-term >/dev/null
    install -d -o root -g root -m 0755 /etc/moqui
    awk 'found || /^# \/etc\/moqui\/run-as.conf/ {found = 1; print}' <<<"$setup" >/etc/moqui/run-as.conf
    chmod 0644 /etc/moqui/run-as.conf
    echo "== the setup term-exec --print-setup printed" >&2
    cat /etc/sudoers.d/moqui-term /etc/moqui/run-as.conf >&2

    # the server's own copy, which its user could replace: --print-setup moves it aside, and term-exec refuses it even
    # where a sudoers line lets sudo run it
    unsafe=/home/srv/moqui
    install -o srv -g srv -m 0755 "$MOQUI_BIN" "$unsafe"
    if ! sudo -u srv env USER=srv "$unsafe" term-exec --print-setup | grep -q "install -o root -g root -m 0755 $unsafe $SAFE"; then
        echo "FAIL: --print-setup of a binary its user could replace does not install a copy" >&2
        exit 1
    fi
    echo "srv ALL=(root) NOPASSWD: $unsafe term-exec --run-as *" >/etc/sudoers.d/moqui-term-unsafe
    chmod 0440 /etc/sudoers.d/moqui-term-unsafe
    refused=$(sudo -u srv script -qec "sudo -n -- $unsafe term-exec --run-as $ACCOUNT --spec-file /nonexistent" /dev/null 2>&1 || true)
    rm /etc/sudoers.d/moqui-term-unsafe
    if ! grep -q "is not root's" <<<"$refused"; then
        echo "FAIL: term-exec ran from a binary its user could replace: $refused" >&2
        exit 1
    fi
    echo "== refused, as it should be: $(tr -d '\r' <<<"$refused" | head -1)" >&2

    echo "== $TEST as srv, with $ACCOUNT" >&2
    exec sudo -u srv env HOME=/home/srv USER=srv PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
        MOQUI_RUNAS_TEST_ACCOUNT="$ACCOUNT" MOQUI_RUNAS_TEST_EXEC="$SAFE" \
        "$IT_BIN" --ignored --exact "$TEST" --nocapture
fi

cd "$(dirname "$0")/.."
root=$(pwd)
image=${1:-}
if [ -z "$image" ]; then
    version=$(. /etc/os-release 2>/dev/null && [ "${ID:-}" = ubuntu ] && echo "${VERSION_ID:-}" || true)
    image=ubuntu:${version:-latest}
fi
target=$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])')
echo "== cargo build -p moqui" >&2
cargo build -p moqui
echo "== cargo test -p moqui-host --test it --no-run" >&2
it=$(cargo test -p moqui-host --test it --no-run --message-format=json |
    python3 -c 'import json, sys
for line in sys.stdin:
    msg = json.loads(line)
    if msg.get("reason") == "compiler-artifact" and msg.get("target", {}).get("name") == "it" and msg.get("executable"):
        print(msg["executable"])' | tail -1)
[ -n "$it" ] || { echo "no it test binary" >&2; exit 1; }
mounts=(-v "$root:$root")
case "$target" in "$root"/*) ;; *) mounts+=(-v "$target:$target") ;; esac
echo "== $image" >&2
docker run --rm --shm-size=1g "${mounts[@]}" -w "$root" \
    -e HOST_UID="$(id -u)" -e MOQUI_BIN="$target/debug/moqui" -e IT_BIN="$it" \
    "$image" bash "$root/scripts/test-runas-docker.sh" --inside
