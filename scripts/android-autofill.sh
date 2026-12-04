#!/usr/bin/env bash
# The autofill service and the share target on the emulator (plans/archive/Autofill-Tools.md §3.12, AT7; docs/ui/Mobile-Client.md,
# Share and autofill):
#   - the server half: mr-boss's acceptance spec VaultAndroidFixtures (vault.droid, with a password and single-use codes)
#     run by `moqui test --serve` on a scratch database, served on 127.0.0.1:$port, which the app reaches through
#     `adb reverse` as http://localhost:$port; the test site (crates/moqui-desktop/acceptance/site, the desktop tools
#     walk's sign-in and sign-up pages) served by the walk on 127.0.0.1:$site and $site+1, reached the same way;
#   - the device half: the debug APK installed with its runtime permissions granted and its data cleared, and
#     scripts/android-autofill.py over the app's WebView and Chrome's DevTools sockets and Android's own UI
#     (uiautomator): the PIN set and a fingerprint enrolled, a vault with a sign-in for the site (and a TOTP seed) made
#     and its key remembered on the phone; the app made Android's autofill service and Chrome set to "Autofill using
#     another service"; with the app stopped, Chrome's sign-in form filled through "Sign in with MR Moqui" (the unlock by
#     the finger, the pick), the code on the clipboard; a sign-up saved as a new sign-in from the OS's offer (the save
#     screen turned while it shows) and a changed password saved over the item; the vault locked by the phone's lock in
#     the process the OS started for the service (the next fill asks again); a link shared to today's note and a PNG
#     shared from the Files app to the user's Files, each checked on the server; then the app made the preferred
#     Credential Manager service in Settings, a password through the provider's sheet (navigator.credentials.get), and a
#     passkey made and used on http://localhost through its create and get sheets, the assertion verified here;
#     with --desktop-passkey FILE ({id, publicKey}), a passkey the desktop app made in a web tab signs in on the phone.
# It needs mr-boss (and mr-mantle) in runtime/components/addon and Chrome on the emulator. Not part of ./moq test-all or
# accept-all; run it when asked or when the walk changes (about 4 minutes once the server's data is saved):
#   ./moq android emulator && ./moq android build --target x86_64 --apk
#   scripts/android-autofill.sh [--steps lock,vault,chrome,fill,save-new,save-update,relock,share-text,share-image,provider,
#       password-sheet,passkey,desktop-passkey] [--desktop-passkey FILE]
# It wipes the app's data (pm clear) first, sets the PIN 1111 and at the end clears it (which removes the fingerprints),
# leaves the app as Android's autofill service and preferred credential service and Chrome on "another service", and
# rotates the screen: so it runs on
# an emulator (a serial emulator-*) only, and on another device only with MOQUI_WALK_ANY_DEVICE=1. ANDROID_SERIAL names
# the device (default: the first adb lists); MOQUI_MOBILE_APK the APK (default: the universal debug APK of ./moq android
# build --apk); MOQUI_WALK_PORT the server's port (18092); MOQUI_WALK_SITE the test site's first port (8621);
# MOQUI_WALK_PACKAGE the moq package of the server binary (release by default; debug for ./moq build --debug);
# MOQUI_DEVTOOLS_PORT the app's DevTools port (9233, Chrome's the next); MOQUI_AUTOFILL_EVIDENCE the evidence directory
# (target/android-checks/<date>-autofill). The server's log is target/autofill-walk/server.log.
set -euo pipefail
cd "$(dirname "$0")/.."
started=$(date +%s)
port=${MOQUI_WALK_PORT:-18092}
site=${MOQUI_WALK_SITE:-8621}
devtools=${MOQUI_DEVTOOLS_PORT:-9233}
chrome=$((devtools + 1))
package_opt=--${MOQUI_WALK_PACKAGE:-release}
apk=${MOQUI_MOBILE_APK:-crates/moqui-mobile/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk}
evidence=${MOQUI_AUTOFILL_EVIDENCE:-target/android-checks/$(date +%Y-%m-%d)-autofill}
sdk=${ANDROID_HOME:-$HOME/Android/Sdk}
adb_bin=$sdk/platform-tools/adb
out=target/autofill-walk
app=org.moqui.mobile
[ -x "$adb_bin" ] || { echo "no adb in $sdk (ANDROID_HOME)" >&2; exit 1; }
serial=${ANDROID_SERIAL:-$("$adb_bin" devices | sed -n 's/^\([^[:space:]]*\)[[:space:]]*device$/\1/p' | head -1)}
[ -n "$serial" ] || { echo "no device: ./moq android emulator, or a phone over adb" >&2; exit 1; }
case "$serial" in
emulator-*) ;;
*)
    [ "${MOQUI_WALK_ANY_DEVICE:-}" = 1 ] || {
        echo "$serial is not an emulator: the walk wipes the app's data, sets and clears the screen lock (which removes" \
            "the fingerprints) and changes the autofill service; MOQUI_WALK_ANY_DEVICE=1 runs it there all the same" >&2
        exit 1
    }
    ;;
esac
[ -f "$apk" ] || { echo "no APK at $apk: ./moq android build --target x86_64 --apk" >&2; exit 1; }
[ -d runtime/components/addon/mr-boss ] || { echo "no mr-boss in runtime/components/addon (./moq component-get mr-boss)" >&2; exit 1; }
"$adb_bin" -s "$serial" shell pm path com.android.chrome >/dev/null 2>&1 || { echo "no Chrome on $serial (a Play image has it)" >&2; exit 1; }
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
# however the script ends: the screen lock cleared (the walk sets PIN 1111), the rotation back to automatic, the app
# force-stopped, the walk's UI dump removed, the reverses and forwards gone, and the server stopped by the end of its
# standard input, else by SIGTERM after 30 seconds and SIGKILL 10 seconds later; a second signal does not cut it short
cleanup() {
    trap '' INT TERM HUP
    exec 3>&-
    adb shell locksettings clear --old 1111 >/dev/null 2>&1 || true
    adb shell settings put system user_rotation 0 >/dev/null 2>&1 || true
    adb shell settings put system accelerometer_rotation 1 >/dev/null 2>&1 || true
    adb shell am force-stop "$app" >/dev/null 2>&1 || true
    adb shell rm -f /sdcard/autofill-walk-ui.xml /sdcard/Pictures/autofill-walk-share.png >/dev/null 2>&1 || true
    for p in "$port" "$site" "$((site + 1))"; do adb reverse --remove "tcp:$p" >/dev/null 2>&1 || true; done
    for p in "$devtools" "$chrome"; do adb forward --remove "tcp:$p" >/dev/null 2>&1 || true; done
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
echo "   serving $(head -1 "$out/ready") after $(elapsed) s" >&2

echo "== installing $apk on $serial, its data cleared" >&2
adb shell am force-stop "$app" >/dev/null 2>&1 || true
adb shell pm clear "$app" >/dev/null 2>&1 || true
adb install -r -g "$apk" >/dev/null
for p in "$port" "$site" "$((site + 1))"; do adb reverse "tcp:$p" "tcp:$p" >/dev/null; done
{
    echo "device: $(adb shell getprop ro.product.model | tr -d '\r'), Android $(adb shell getprop ro.build.version.release | tr -d '\r') (API $(adb shell getprop ro.build.version.sdk | tr -d '\r'))"
    echo "webview: $(adb shell dumpsys package com.google.android.webview | sed -n 's/.*versionName=//p' | head -1 | tr -d '\r')"
    echo "chrome: $(adb shell dumpsys package com.android.chrome | sed -n 's/.*versionName=//p' | head -1 | tr -d '\r')"
    echo "app: $(adb shell dumpsys package "$app" | sed -n 's/.*versionName=//p' | head -1 | tr -d '\r'), git $(git rev-parse --short HEAD) on $(git rev-parse --abbrev-ref HEAD)"
    echo "server: $package_opt, mr-boss $(git -C runtime/components/addon/mr-boss rev-parse --short HEAD 2>/dev/null || echo '?')"
} >"$evidence/device.txt"

echo "== the device half (after $(elapsed) s)" >&2
status=0
"${python[@]}" scripts/android-autofill.py --serial "$serial" --adb "$adb_bin" --devtools "$devtools" --chrome "$chrome" \
    --port "$port" --site "$site" --evidence "$evidence" "$@" 3>&- || status=$?
if [ "$status" -ne 0 ]; then
    adb logcat -d -s moqui-mobile | grep -E ' [EW] ' | tail -20 | sed 's/^/    /' >&2 || true
    echo "FAILED: the autofill walk after $(elapsed) s (the server's log: $out/server.log, the evidence: $evidence)" >&2
    exit 1
fi
echo "The autofill walk passed in $(elapsed) s (the evidence: $evidence)" >&2
