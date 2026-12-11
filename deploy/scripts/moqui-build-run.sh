#!/usr/bin/env bash
# Hard-capped, serialized heavy-build wrapper (plan 17 §4).
#
# Prevents host OOM wedges (e.g. concurrent Android Gradle/NDK + Rust cargo builds filling RAM and zram):
#   1. Serializes heavy builds with flock (only 1 heavy build runs at a time by default).
#   2. Points TMPDIR to disk-backed /var/tmp/moqui-build (never RAM-backed /tmp tmpfs).
#   3. Caps Gradle heap/daemon and Cargo/CMake parallelism to leave CPU/RAM for sshd, tailscaled, and T3 Code.
#   4. Runs inside a memory/swap/CPU-capped systemd user scope (moqui-builds.slice) with oom_score_adj=+900
#      and ManagedOOMMemoryPressure=kill so the kernel or systemd-oomd kills the build long before host daemons.
#
# Usage:
#   deploy/scripts/moqui-build-run.sh [--no-lock] -- <command> [args...]
set -euo pipefail

USE_LOCK=true
while [[ $# -gt 0 ]]; do
    case "$1" in
        --no-lock) USE_LOCK=false; shift ;;
        --) shift; break ;;
        -h|--help)
            sed -n '2,13p' "$0"
            exit 0
            ;;
        *) break ;;
    esac
done

if [[ $# -eq 0 ]]; then
    echo "usage: $0 [--no-lock] -- <command> [args...]" >&2
    exit 2
fi

CPUS="$(nproc 2>/dev/null || echo 4)"
RESERVE_CPUS="${MOQUI_BUILD_RESERVE_CPUS:-2}"
BUILD_JOBS=$(( CPUS > RESERVE_CPUS ? CPUS - RESERVE_CPUS : 1 ))
CPU_QUOTA_PCT=$(( BUILD_JOBS * 100 ))

MEMORY_HIGH="${MOQUI_BUILD_MEMORY_HIGH:-50%}"
MEMORY_MAX="${MOQUI_BUILD_MEMORY_MAX:-60%}"
MEMORY_SWAP_MAX="${MOQUI_BUILD_MEMORY_SWAP_MAX:-1G}"
OOM_ADJ="${MOQUI_BUILD_OOM_SCORE_ADJ:-900}"

# Disk-backed temp dir so large build intermediates never fill RAM-backed /tmp tmpfs.
BUILD_TMP="${MOQUI_BUILD_TMPDIR:-/var/tmp/moqui-build-${UID}}"
mkdir -p "$BUILD_TMP"
export TMPDIR="$BUILD_TMP"
export TEMP="$BUILD_TMP"
export TMP="$BUILD_TMP"

# Safe build concurrency and JVM heap caps (can be overridden explicitly by caller).
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-$BUILD_JOBS}"
export CMAKE_BUILD_PARALLEL_LEVEL="${CMAKE_BUILD_PARALLEL_LEVEL:-$BUILD_JOBS}"
export GRADLE_OPTS="${GRADLE_OPTS:--Xmx4g -XX:MaxMetaspaceSize=1g -Dorg.gradle.daemon=false}"
export ORG_GRADLE_DAEMON="${ORG_GRADLE_DAEMON:-false}"

run_wrapped() {
    local cmd=("$@")
    if command -v choom >/dev/null 2>&1; then
        cmd=(choom -n "+${OOM_ADJ}" -- "${cmd[@]}")
    fi
    if command -v systemd-run >/dev/null 2>&1 && systemd-run --user --scope --quiet true 2>/dev/null; then
        exec systemd-run --user --scope --quiet \
            --slice=moqui-builds.slice \
            -p "MemoryHigh=${MEMORY_HIGH}" \
            -p "MemoryMax=${MEMORY_MAX}" \
            -p "MemorySwapMax=${MEMORY_SWAP_MAX}" \
            -p "CPUQuota=${CPU_QUOTA_PCT}%" \
            -p "ManagedOOMMemoryPressure=kill" \
            -- "${cmd[@]}"
    else
        exec "${cmd[@]}"
    fi
}

if $USE_LOCK && command -v flock >/dev/null 2>&1; then
    LOCK_DIR="${XDG_RUNTIME_DIR:-$BUILD_TMP}"
    LOCK_FILE="${LOCK_DIR}/moqui-heavy-build.lock"
    exec 9>"$LOCK_FILE"
    if ! flock -n 9; then
        echo "moqui-build-run: waiting for active heavy build lock ($LOCK_FILE)..." >&2
        flock 9
    fi
fi

run_wrapped "$@"
