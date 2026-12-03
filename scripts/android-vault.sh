#!/usr/bin/env bash
# The vault's device memory on the emulator or a phone over adb (plans/Mobile-Desktop-Exit-Checks.md V5-2, V5-5, V5-6 and
# V5-7; docs/security/Vaults.md, The desktop and mobile apps; docs/ui/Mobile-Client.md, Tests):
#   - the server half: mr-boss's acceptance spec VaultAndroidFixtures (vault.droid, in BOSS_USERS, with a password and
#     single-use codes) run by `moqui test --serve` on a scratch database, served on 127.0.0.1:$port, which the app
#     reaches through `adb reverse` as http://localhost:$port;
#   - the device half: the debug APK installed with its runtime permissions granted and its data cleared, not started,
#     and scripts/android-vault.py over the WebView's DevTools socket and Android's own UI (uiautomator): the PIN set and
#     a fingerprint enrolled before the app starts, the vault key made and remembered, the app's own dialog and the
#     BiometricPrompt answered (`adb emu finger touch`, the PIN), the refusals, a second fingerprint, the power button,
#     the page's Lock, sign-out, and the device taken off the list and revoked with the app stopped.
# It needs mr-boss (and mr-mantle) in runtime/components/addon. Not part of ./moq test-all or accept-all; run it when
# asked or when the walk changes (about 15 minutes, five of them V5-6's wait; --skip-taken-off-open leaves that out):
#   ./moq android emulator && ./moq android build --target x86_64 --apk
#   scripts/android-vault.sh [--skip-taken-off-open]
# It wipes the app's data (pm clear) first, and it sets and at the end clears the screen lock (PIN 1111), which removes
# the fingerprints: so it runs on an emulator (a serial emulator-*) only, and on another device only with
# MOQUI_VAULT_ANY_DEVICE=1. ANDROID_SERIAL names the device (default: the first adb lists);
# MOQUI_MOBILE_APK the APK (default: the universal debug APK of ./moq android build --apk); MOQUI_WALK_PORT the server's
# port (18091); MOQUI_WALK_PACKAGE the moq package of the server binary (release, target/release/moqui, by default;
# debug for ./moq build --debug); MOQUI_DEVTOOLS_PORT the DevTools port (9233); MOQUI_VAULT_EVIDENCE the evidence
# directory (target/android-checks/<date>-vault). The server's log is target/vault-walk/server.log.
set -euo pipefail
cd "$(dirname "$0")/.."
started=$(date +%s)
port=${MOQUI_WALK_PORT:-18091}
devtools=${MOQUI_DEVTOOLS_PORT:-9233}
package_opt=--${MOQUI_WALK_PACKAGE:-release}
apk=${MOQUI_MOBILE_APK:-crates/moqui-mobile/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk}
evidence=${MOQUI_VAULT_EVIDENCE:-target/android-checks/$(date +%Y-%m-%d)-vault}
sdk=${ANDROID_HOME:-$HOME/Android/Sdk}
adb_bin=$sdk/platform-tools/adb
out=target/vault-walk
app=org.moqui.mobile
[ -x "$adb_bin" ] || { echo "no adb in $sdk (ANDROID_HOME)" >&2; exit 1; }
serial=${ANDROID_SERIAL:-$("$adb_bin" devices | sed -n 's/^\([^[:space:]]*\)[[:space:]]*device$/\1/p' | head -1)}
[ -n "$serial" ] || { echo "no device: ./moq android emulator, or a phone over adb" >&2; exit 1; }
case "$serial" in
emulator-*) ;;
*)
    [ "${MOQUI_VAULT_ANY_DEVICE:-}" = 1 ] || {
        echo "$serial is not an emulator: the walk wipes the app's data and sets and clears the screen lock, which removes" \
            "the fingerprints; MOQUI_VAULT_ANY_DEVICE=1 runs it there all the same" >&2
        exit 1
    }
    ;;
esac
[ -f "$apk" ] || { echo "no APK at $apk: ./moq android build --target x86_64 --apk" >&2; exit 1; }
[ -d runtime/components/addon/mr-boss ] || { echo "no mr-boss in runtime/components/addon (./moq component-get mr-boss)" >&2; exit 1; }
# -P (Python 3.11 and later) leaves the script's directory off sys.path and keeps the user's site-packages
python=(python3 -P)
"${python[@]}" -c '' 2>/dev/null || python=(python3)
"${python[@]}" -c 'import websocket' 2>/dev/null || { echo "python3 needs websocket-client (pip install websocket-client)" >&2; exit 1; }
# fd 3 (the server's standard input, below) closed for each child, so none holds it open past this script
adb() { "$adb_bin" -s "$serial" "$@" 3>&-; }
elapsed() { echo "$(($(date +%s) - started))"; }

rm -rf "$out"
mkdir -p "$out" "$evidence"
# The server: its standard input a pipe this script holds open, so it stops when the script ends however it ends
mkfifo "$out/stdin"
echo "== the server half: moqui test mr-boss --acceptance --spec VaultAndroidFixtures --serve 127.0.0.1:$port" >&2
./moq test "$package_opt" --nobuild mr-boss --acceptance --spec VaultAndroidFixtures --db snapshot \
    --serve "127.0.0.1:$port" --ready-file "$out/ready" <"$out/stdin" >"$out/server.log" 2>&1 &
server=$!
exec 3>"$out/stdin"
# however the script ends: the screen lock cleared (the walk sets PIN 1111), the app force-stopped, the walk's UI dump
# removed, the forwards gone, and the server stopped by the end of its standard input, else by SIGTERM after 30 seconds
# and SIGKILL 10 seconds later; a second signal does not cut the cleanup short
cleanup() {
    trap '' INT TERM HUP
    exec 3>&-
    adb shell locksettings clear --old 1111 >/dev/null 2>&1 || true
    adb shell am force-stop "$app" >/dev/null 2>&1 || true
    adb shell rm -f /sdcard/vault-walk-ui.xml >/dev/null 2>&1 || true
    adb reverse --remove "tcp:$port" >/dev/null 2>&1 || true
    adb forward --remove "tcp:$devtools" >/dev/null 2>&1 || true
    for _ in $(seq 1 30); do
        kill -0 "$server" 2>/dev/null || break
        sleep 1
    done
    kill "$server" 2>/dev/null || true
    for _ in $(seq 1 10); do
        kill -0 "$server" 2>/dev/null || break
        sleep 1
    done
    kill -KILL "$server" 2>/dev/null || true
    wait "$server" 2>/dev/null || true
}
trap cleanup EXIT
trap 'exit 1' INT TERM HUP
# a first run loads the data into a snapshot (minutes); later ones restore it (seconds)
for _ in $(seq 1 1800); do
    [ -s "$out/ready" ] && break
    kill -0 "$server" 2>/dev/null || { tail -30 "$out/server.log" >&2; echo "FAILED: the server half ended (its log above)" >&2; exit 1; }
    sleep 1
done
[ -s "$out/ready" ] || { echo "FAILED: the server did not start in 30 minutes" >&2; exit 1; }
grep -E 'VaultAndroidFixtures|PASSED|FAILED' "$out/server.log" | grep -v '^\s*$' | tail -5 | sed 's/^/   /' >&2 || true
echo "   serving $(head -1 "$out/ready") after $(elapsed) s" >&2

echo "== installing $apk on $serial, its data cleared" >&2
adb shell am force-stop "$app" >/dev/null 2>&1 || true
adb shell pm clear "$app" >/dev/null 2>&1 || true
adb install -r -g "$apk" >/dev/null
adb reverse "tcp:$port" "tcp:$port" >/dev/null
{
    echo "device: $(adb shell getprop ro.product.model | tr -d '\r'), Android $(adb shell getprop ro.build.version.release | tr -d '\r') (API $(adb shell getprop ro.build.version.sdk | tr -d '\r'))"
    echo "webview: $(adb shell dumpsys package com.google.android.webview | sed -n 's/.*versionName=//p' | head -1 | tr -d '\r')"
    echo "app: $(adb shell dumpsys package "$app" | sed -n 's/.*versionName=//p' | head -1 | tr -d '\r'), git $(git rev-parse --short HEAD) on $(git rev-parse --abbrev-ref HEAD)"
    echo "server: $package_opt, mr-boss $(git -C runtime/components/addon/mr-boss rev-parse --short HEAD 2>/dev/null || echo '?')"
} >"$evidence/device.txt"

echo "== the device half (after $(elapsed) s)" >&2
status=0
"${python[@]}" scripts/android-vault.py --devtools "$devtools" --serial "$serial" --adb "$adb_bin" --port "$port" \
    --evidence "$evidence" "$@" 3>&- || status=$?
cp "$out/server.log" "$evidence/server.log" 2>/dev/null || true
if [ "$status" -ne 0 ]; then
    adb logcat -d -s moqui-mobile | grep -E ' [EW] ' | tail -20 | sed 's/^/    /' >&2 || true
    echo "FAILED: the vault walk (the phone) after $(elapsed) s (the server's log: $out/server.log, the evidence: $evidence)" >&2
    exit 1
fi
echo "The vault walk (the phone) passed in $(elapsed) s (the evidence: $evidence)" >&2
