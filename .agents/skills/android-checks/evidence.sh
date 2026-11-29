#!/usr/bin/env bash
# Keep one evidence bundle of an Android check (.agents/skills/android-checks/SKILL.md):
#   evidence.sh <run> <label> [command...]
# Runs the command (if given) and keeps its output and exit code, then writes target/android-checks/<run>/<label>/:
#   command.txt  the command, the time, its exit code and its output
#   screen.png   the device's screen after the command
#   logcat.txt   the full logcat since the last `adb logcat -c`
#   device.txt   the device, Android version, app version, git SHA and branch
# Exits with the command's exit code, so a failing check still keeps its bundle.
# ANDROID_SERIAL names the device (default: the first adb lists).
set -uo pipefail
[ $# -ge 2 ] || { echo "usage: $0 <run> <label> [command...]" >&2; exit 2; }
run=$1 label=$2
shift 2
cd "$(dirname "$0")/../../.."
sdk=${ANDROID_HOME:-$HOME/Android/Sdk}
adb_bin=$sdk/platform-tools/adb
[ -x "$adb_bin" ] || adb_bin=$(command -v adb) || { echo "no adb in $sdk (ANDROID_HOME)" >&2; exit 1; }
serial=${ANDROID_SERIAL:-$("$adb_bin" devices | sed -n 's/^\([^[:space:]]*\)[[:space:]]*device$/\1/p' | head -1)}
[ -n "$serial" ] || { echo "no device: ./moq android emulator, or a phone over adb" >&2; exit 1; }
adb() { "$adb_bin" -s "$serial" "$@"; }
package=org.moqui.mobile
dir=target/android-checks/$run/$label
mkdir -p "$dir"

status=0
{
    echo "time: $(date -Is)"
    echo "command: ${*:-(none)}"
    if [ $# -gt 0 ]; then
        echo "--- output"
        "$@" 2>&1
        status=$?
        echo "--- exit code: $status"
    fi
} >"$dir/command.txt"
# The block above runs in this shell (braces, not a subshell), so it keeps $status. Print the output for the caller.
cat "$dir/command.txt"

adb exec-out screencap -p >"$dir/screen.png" || echo "screen capture failed" >&2
adb logcat -d -v threadtime >"$dir/logcat.txt" || echo "logcat failed" >&2
{
    echo "time: $(date -Is)"
    echo "serial: $serial"
    echo "model: $(adb shell getprop ro.product.model | tr -d '\r')"
    echo "android: $(adb shell getprop ro.build.version.release | tr -d '\r') (API $(adb shell getprop ro.build.version.sdk | tr -d '\r'))"
    echo "emulator: $([ "$(adb shell getprop ro.kernel.qemu | tr -d '\r')" = 1 ] && echo yes || echo no)"
    echo "app: $(adb shell dumpsys package "$package" | grep -m1 -E 'versionName=' | tr -d '\r' | sed 's/^ *//')"
    echo "app debuggable: $(adb shell dumpsys package "$package" | grep -q 'flags=\[.*DEBUGGABLE' && echo yes || echo no)"
    echo "git: $(git rev-parse HEAD) ($(git rev-parse --abbrev-ref HEAD))$(git diff --quiet HEAD || echo ', with uncommitted changes')"
} >"$dir/device.txt"
echo "== evidence in $dir" >&2
exit "$status"
