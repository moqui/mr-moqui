#!/usr/bin/env bash
# Host OOM & memory-exhaustion hardening for homelab Linux nodes (plan 17 §4).
#
# Prevents host wedges where heavy builds + RAM-backed /tmp fill all RAM/zram and stall sshd/tailscaled/t3code:
#   - User mode (`apply-user`): installs user-level systemd protections (t3code.service MemoryLow/CPUWeight,
#     moqui-builds.slice caps, and hourly stale /tmp + /dev/shm cleanup timer) with NO sudo required.
#   - System mode (`apply`, requires sudo): also protects sshd + tailscaled (OOMScoreAdjust=-900, MemoryMin=128M),
#     caps /tmp tmpfs at 2G, adds 6h systemd-tmpfiles sweep, and tightens systemd-oomd SwapUsedLimit=60%.
#
# Usage:
#   deploy/install/harden-host-memory.sh status
#   deploy/install/harden-host-memory.sh apply-user [--dry-run]
#   deploy/install/harden-host-memory.sh apply [--dry-run]
set -euo pipefail

DRY_RUN=false
CMD="${1:-status}"
shift || true
while [[ $# -gt 0 ]]; do
    case "$1" in
        --dry-run) DRY_RUN=true; shift ;;
        *) echo "harden-host-memory: unknown arg: $1" >&2; exit 2 ;;
    esac
done

TMP_MAX_SIZE="${MOQUI_TMPFS_TMP_SIZE:-2G}"
BUILD_MEM_HIGH="${MOQUI_BUILD_MEMORY_HIGH:-50%}"
BUILD_MEM_MAX="${MOQUI_BUILD_MEMORY_MAX:-60%}"
BUILD_SWAP_MAX="${MOQUI_BUILD_MEMORY_SWAP_MAX:-1G}"

log() { printf 'harden-host-memory: %s\n' "$*"; }

write_user_file() {
    local path="$1" content="$2"
    if $DRY_RUN; then
        printf '[dry-run] write %s\n' "$path"
        return 0
    fi
    mkdir -p "$(dirname "$path")"
    printf '%s\n' "$content" >"$path"
    log "wrote $path"
}

write_root_file() {
    local path="$1" content="$2"
    if $DRY_RUN; then
        printf '[dry-run sudo] write %s\n' "$path"
        return 0
    fi
    sudo mkdir -p "$(dirname "$path")"
    printf '%s\n' "$content" | sudo tee "$path" >/dev/null
    log "wrote $path"
}

cmd_status() {
    echo "=== Memory & Swap ==="
    free -h
    echo "=== RAM-backed tmpfs (/tmp, /dev/shm) ==="
    df -hT /tmp /dev/shm 2>/dev/null || true
    echo "=== systemd-oomd ==="
    systemctl is-active systemd-oomd 2>/dev/null || echo "inactive"
    echo "=== Guard files ==="
    for f in \
        "$HOME/.config/systemd/user/moqui-builds.slice" \
        "$HOME/.config/systemd/user/t3code.service.d/10-moqui-oom-protect.conf" \
        "$HOME/.config/systemd/user/moqui-tmp-clean.timer" \
        /etc/systemd/system/sshd.service.d/10-moqui-oom-protect.conf \
        /etc/systemd/system/tailscaled.service.d/10-moqui-oom-protect.conf \
        /etc/systemd/system/tmp.mount.d/10-moqui-size-cap.conf \
        /etc/tmpfiles.d/moqui-tmp-cleanup.conf \
        /etc/systemd/oomd.conf.d/10-moqui.conf; do
        if [[ -f "$f" ]]; then
            printf '  [present] %s\n' "$f"
        else
            printf '  [missing] %s\n' "$f"
        fi
    done
}

cmd_apply_user() {
    write_user_file "$HOME/.config/systemd/user/moqui-builds.slice" "[Unit]
Description=Hard-capped slice for heavy builds (Gradle, Cargo, NDK)

[Slice]
MemoryHigh=${BUILD_MEM_HIGH}
MemoryMax=${BUILD_MEM_MAX}
MemorySwapMax=${BUILD_SWAP_MAX}
ManagedOOMMemoryPressure=kill
ManagedOOMSwap=kill"

    write_user_file "$HOME/.config/systemd/user/t3code.service.d/10-moqui-oom-protect.conf" "[Service]
MemoryLow=512M
CPUWeight=500
IOWeight=500"

    write_user_file "$HOME/.config/systemd/user/moqui-tmp-clean.service" "[Unit]
Description=Sweep stale (>6h) user files from RAM-backed /tmp and /dev/shm

[Service]
Type=oneshot
ExecStart=/usr/bin/bash -c 'find /tmp /dev/shm -maxdepth 3 -user \"\$(id -un)\" -mmin +360 -not -name \"*.sock\" -not -name \"*.lock\" -type f -delete 2>/dev/null || true'"

    write_user_file "$HOME/.config/systemd/user/moqui-tmp-clean.timer" "[Unit]
Description=Hourly sweep of stale user files in /tmp and /dev/shm

[Timer]
OnBootSec=15m
OnUnitActiveSec=1h
Persistent=true

[Install]
WantedBy=timers.target"

    if $DRY_RUN; then
        printf '[dry-run] systemctl --user daemon-reload && systemctl --user enable --now moqui-tmp-clean.timer\n'
    elif command -v systemctl >/dev/null 2>&1; then
        systemctl --user daemon-reload 2>/dev/null || true
        systemctl --user enable --now moqui-tmp-clean.timer 2>/dev/null || true
        log "enabled user moqui-tmp-clean.timer and reloaded user systemd units"
    fi
}

cmd_apply_system() {
    cmd_apply_user

    write_root_file "/etc/systemd/system/sshd.service.d/10-moqui-oom-protect.conf" "[Service]
OOMScoreAdjust=-900
MemoryMin=128M
CPUWeight=500
IOWeight=500"

    write_root_file "/etc/systemd/system/tailscaled.service.d/10-moqui-oom-protect.conf" "[Service]
OOMScoreAdjust=-900
MemoryMin=128M
CPUWeight=500
IOWeight=500"

    write_root_file "/etc/systemd/system/moqui-builds.slice" "[Unit]
Description=System hard-capped slice for heavy builds

[Slice]
MemoryHigh=${BUILD_MEM_HIGH}
MemoryMax=${BUILD_MEM_MAX}
MemorySwapMax=${BUILD_SWAP_MAX}
ManagedOOMMemoryPressure=kill
ManagedOOMSwap=kill"

    write_root_file "/etc/systemd/system/tmp.mount.d/10-moqui-size-cap.conf" "[Mount]
Options=mode=1777,strictatime,nosuid,nodev,size=${TMP_MAX_SIZE},nr_inodes=256k"

    write_root_file "/etc/tmpfiles.d/moqui-tmp-cleanup.conf" "# Cap stale files in RAM-backed /tmp and disk-backed /var/tmp/moqui-build
d /tmp 1777 root root 6h
d /var/tmp/moqui-build 1777 root root 24h"

    write_root_file "/etc/systemd/oomd.conf.d/10-moqui.conf" "[OOM]
SwapUsedLimit=60%
DefaultMemoryPressureDurationSec=15s"

    if $DRY_RUN; then
        printf '[dry-run sudo] systemctl daemon-reload && sudo mount -o remount,size=%s /tmp && sudo systemctl restart systemd-oomd\n' "$TMP_MAX_SIZE"
    else
        sudo systemctl daemon-reload
        sudo mount -o "remount,size=${TMP_MAX_SIZE}" /tmp 2>/dev/null || true
        sudo systemctl enable --now systemd-oomd 2>/dev/null || true
        sudo systemctl restart systemd-oomd 2>/dev/null || true
        log "applied system OOM protections, /tmp size=${TMP_MAX_SIZE}, and systemd-oomd SwapUsedLimit=60%"
    fi
}

case "$CMD" in
    status) cmd_status ;;
    apply-user) cmd_apply_user ;;
    apply) cmd_apply_system ;;
    *) echo "usage: $0 {status|apply-user|apply} [--dry-run]" >&2; exit 2 ;;
esac
