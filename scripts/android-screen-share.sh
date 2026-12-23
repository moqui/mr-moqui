#!/usr/bin/env bash
# This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
#
# The acceptance walk of the Android native screen share on the emulator, with its server and browser
# (scripts/android-screen-share.md; docs/ui/Mobile-Client.md, Tests):
#   - the server: the basic-comms spec CallClientFixtures (calls.client.b and calls.client.c) run by `moqui test --serve`
#     on a scratch database, with call media on, served on 127.0.0.1:$port, which the app reaches through `adb reverse`
#     as http://localhost:$port;
#   - the app: the debug APK installed with its runtime permissions granted and its data cleared, started, and signed in
#     as calls.client.b;
#   - the browser: a Chromium with fake media devices and its own profile, signed in as calls.client.c on BasicComms'
#     Calls;
#   - the walk: scripts/android-screen-share.py, run $passes times on the same APK and server.
# Not part of ./moq test-all or accept-all; run it when asked or when the walk changes:
#   ./moq android emulator && ./moq android build --target x86_64 --apk && ./moq build
#   scripts/android-screen-share.sh
# Emulator only: it wipes the app's data (pm clear) first.
# ANDROID_SERIAL names the emulator (default: the first adb lists); MOQUI_MOBILE_APK the APK (default: the universal
# debug APK of ./moq android build --apk); MOQUI_WALK_PORT the server's port (18120); MOQUI_WALK_MEDIA_HOST the host
# IPv4 address for call media, which the emulator and Chromium reach over UDP (default: the address of the default
# route); MOQUI_WALK_MEDIA_PORT its port (18122); MOQUI_WALK_PACKAGE the moq package of the server binary (release by
# default; debug for ./moq build --debug); MOQUI_WALK_PASSES the number of passes (2); MOQUI_CHROMIUM the browser
# (default: runtime/chromium/chrome, else chromium, chromium-browser or google-chrome on PATH); MOQUI_WALK_HEADED=1
# shows its window. MOQUI_DEVTOOLS_PORT (9321) and MOQUI_BROWSER_DEVTOOLS_PORT (9322) move the DevTools ports.
# Output goes to target/screen-share-walk: server.log, chromium.log, and pass-<n>/ with each pass's screens and log.
set -euo pipefail
cd "$(dirname "$0")/.."
started=$(date +%s)
port=${MOQUI_WALK_PORT:-18120}
media_port=${MOQUI_WALK_MEDIA_PORT:-18122}
devtools=${MOQUI_DEVTOOLS_PORT:-9321}
browser_devtools=${MOQUI_BROWSER_DEVTOOLS_PORT:-9322}
passes=${MOQUI_WALK_PASSES:-2}
package_opt=--${MOQUI_WALK_PACKAGE:-release}
apk=${MOQUI_MOBILE_APK:-crates/moqui-mobile/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk}
sdk=${ANDROID_HOME:-$HOME/Android/Sdk}
adb_bin=$sdk/platform-tools/adb
out=target/screen-share-walk
app=org.moqui.mobile
origin=http://localhost:$port
password='Meadow-quartz-43!'
[ -x "$adb_bin" ] || { echo "no adb in $sdk (ANDROID_HOME)" >&2; exit 1; }
# android-screen-share.py runs adb from PATH
export PATH="$sdk/platform-tools:$PATH"
serial=${ANDROID_SERIAL:-$("$adb_bin" devices | sed -n 's/^\([^[:space:]]*\)[[:space:]]*device$/\1/p' | head -1)}
[ -n "$serial" ] || { echo "no device: ./moq android emulator" >&2; exit 1; }
case "$serial" in
emulator-*) ;;
*) echo "$serial is not an emulator: the walk runs only on one (it clears the app's data)" >&2; exit 1 ;;
esac
[ -f "$apk" ] || { echo "no APK at $apk: ./moq android build --target x86_64 --apk" >&2; exit 1; }
media_host=${MOQUI_WALK_MEDIA_HOST:-$(ip -4 route get 1.1.1.1 2>/dev/null | sed -n 's/.* src \([0-9.]*\).*/\1/p')}
[ -n "$media_host" ] || { echo "no host IPv4 address for call media: set MOQUI_WALK_MEDIA_HOST" >&2; exit 1; }
chromium=${MOQUI_CHROMIUM:-}
if [ -z "$chromium" ]; then
    if [ -x runtime/chromium/chrome ]; then
        chromium=runtime/chromium/chrome
    else
        chromium=$(command -v chromium || command -v chromium-browser || command -v google-chrome || true)
    fi
fi
[ -n "$chromium" ] && [ -x "$chromium" ] || { echo "no Chromium: ./moq chromium-download, or set MOQUI_CHROMIUM" >&2; exit 1; }
# not -P: the walk imports android_screen_receiver from its own directory
python3 -c 'import websocket' 2>/dev/null || { echo "python3 needs websocket-client (pip install websocket-client)" >&2; exit 1; }
# fd 3 (the server's standard input, below) closed for each child, so none holds it open past this script
adb() { "$adb_bin" -s "$serial" "$@" 3>&-; }
elapsed() { echo "$(($(date +%s) - started))"; }

rm -rf "$out"
mkdir -p "$out"
# The server: its standard input a pipe this script holds open, so it stops when the script ends however it ends
mkfifo "$out/stdin"
echo "== the server: moqui test basic-comms --spec CallClientFixtures --serve 127.0.0.1:$port, media on $media_host:$media_port" >&2
moqui_conf__media_server__enabled=true \
moqui_conf__media_server__host="$media_host" \
moqui_conf__media_server__port="$media_port" \
moqui_conf__calls__direct_path=false \
    ./moq test "$package_opt" --nobuild basic-comms --spec CallClientFixtures --db snapshot \
    --serve "127.0.0.1:$port" --ready-file "$out/ready" <"$out/stdin" >"$out/server.log" 2>&1 &
server=$!
exec 3>"$out/stdin"
browser=
# however the script ends (a signal too): Chromium closed, the app force-stopped (so no share is left on), the forwards
# gone, and the server stopped by the end of its standard input, else by SIGTERM after 30 seconds and SIGKILL 10
# seconds later; a second signal does not cut the cleanup short
cleanup() {
    trap '' INT TERM HUP
    exec 3>&-
    [ -z "$browser" ] || kill "$browser" 2>/dev/null || true
    adb shell am force-stop "$app" >/dev/null 2>&1 || true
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
    [ -z "$browser" ] || wait "$browser" 2>/dev/null || true
}
trap cleanup EXIT
trap 'exit 1' INT TERM HUP
# a first run loads the data into a snapshot (minutes); later ones restore it (seconds)
for _ in $(seq 1 1800); do
    [ -s "$out/ready" ] && break
    kill -0 "$server" 2>/dev/null || { tail -30 "$out/server.log" >&2; echo "FAILED: the server ended (its log above)" >&2; exit 1; }
    sleep 1
done
[ -s "$out/ready" ] || { echo "FAILED: the server did not start in 30 minutes" >&2; exit 1; }
echo "   serving $(head -1 "$out/ready") after $(elapsed) s" >&2

echo "== installing $apk on $serial, its data cleared" >&2
adb shell pm clear "$app" >/dev/null 2>&1 || true
adb install -r -g "$apk" >/dev/null
adb reverse "tcp:$port" "tcp:$port" >/dev/null
adb logcat -c
adb shell am start -W -n "$app/.MainActivity" >/dev/null
for _ in $(seq 1 30); do
    adb logcat -d -s moqui-mobile | grep -q 'moqui-mobile: the shell loaded' && break
    sleep 1
done
app_pid=$(adb shell pidof "$app" | tr -d '\r')
[ -n "$app_pid" ] || { echo "FAILED: the app is not running" >&2; exit 1; }
adb forward "tcp:$devtools" "localabstract:webview_devtools_remote_$app_pid" >/dev/null

echo "== Chromium ($chromium) on $origin/Login" >&2
headless=(--headless=new)
[ "${MOQUI_WALK_HEADED:-0}" = 1 ] && headless=()
"$chromium" "${headless[@]}" --user-data-dir="$PWD/$out/chromium" --remote-debugging-port="$browser_devtools" \
    --no-first-run --no-default-browser-check --use-fake-ui-for-media-stream --use-fake-device-for-media-stream \
    "$origin/Login" 3>&- >"$out/chromium.log" 2>&1 &
browser=$!

echo "== the walk, $passes passes (after $(elapsed) s)" >&2
for pass in $(seq 1 "$passes"); do
    sign_in=()
    [ "$pass" = 1 ] && sign_in=(--sign-in --password "$password")
    status=0
    python3 -B scripts/android-screen-share.py --serial "$serial" \
        --app-devtools "$devtools" --browser-devtools "$browser_devtools" --browser-origin "$origin" \
        --out "$out/pass-$pass" "${sign_in[@]}" 3>&- 2>&1 | tee "$out/pass-$pass.log" || status=$?
    if [ "$status" -ne 0 ]; then
        adb logcat -d >"$out/pass-$pass-logcat.txt" 2>&1 || true
        echo "FAILED: pass $pass after $(elapsed) s (its log: $out/pass-$pass.log, logcat: $out/pass-$pass-logcat.txt," \
            "the server's log: $out/server.log)" >&2
        exit 1
    fi
done
echo "android-screen-share passed $passes times in $(elapsed) s (evidence: $out)" >&2
