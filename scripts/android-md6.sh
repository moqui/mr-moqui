#!/usr/bin/env bash
# This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
#
# The Android app's exit checks MD6 on the emulator (plans/Mobile-Desktop-Exit-Checks.md MD6; docs/ui/Mobile-Client.md,
# Tests), with its two servers, its relay and a browser:
#   - two servers: mr-boss's acceptance spec MobileAndroidFixtures (md6.droid with a password and single-use codes,
#     md6.peer, their rooms, mail threads and hosted mail accounts) run by `moqui test --serve` on scratch databases, with
#     call media on and the mail's sends kept by the server (email-client capture-sends), on 127.0.0.1:$port and
#     127.0.0.1:$port2;
#   - the relay (scripts/android_drop_relay.py) on 127.0.0.1:$relay to the first server, which the app's first account
#     uses through `adb reverse` (the second server is reached as it is): it cuts every connection for offline, which
#     airplane mode alone does not (adb's own channel carries the app's connection), and drops the answers of POSTs for
#     MD5's lost answers;
#   - the app: the debug APK installed with its runtime permissions granted and its data cleared, started, and signed in
#     as md6.droid (a code) on the first server;
#   - a Chromium with fake media devices, signed in as md6.peer on the first server (its chat's crypto device, its calls);
#   - the walk: scripts/android-md6.py, its steps (all by default, or MOQUI_MD6_STEPS, comma-separated).
# Not part of ./moq test-all or accept-all; run it when asked or when the walk changes (about half an hour):
#   ./moq android emulator && ./moq android build --target x86_64 --apk
#   scripts/android-md6.sh
# It wipes the app's data (pm clear), turns airplane mode, Wi-Fi and data off and on, sets and clears a screen lock (PIN
# 1111) and forces Doze: so it runs on an emulator (a serial emulator-*) only, and on another device only with
# MOQUI_WALK_ANY_DEVICE=1 (or the older MOQUI_MD6_ANY_DEVICE=1). The ring checks need the UnifiedPush distributor ntfy
# installed and opened once (it registers the app's endpoint at ntfy.sh, so the emulator needs the internet). The check of md6-2 (the first open offline) is a
# fresh install, done by hand (Exit-Checks MD6 check 2); md6-12 runs with MOQUI_MD6_UPGRADE_APK, a build of the same app
# with a higher version code (gen/android/app/tauri.properties' versionCode, git-ignored, then Gradle's
# assembleUniversalDebug without the Rust tasks).
# ANDROID_SERIAL names the device; MOQUI_MOBILE_APK the APK; MOQUI_WALK_PORT the first server's port (18301; the relay is
# it + 10, the second server it + 100, each one's call media its port + 2); MOQUI_WALK_PACKAGE the moq package of the
# server binary (release by default); MOQUI_CHROMIUM the browser; MOQUI_DEVTOOLS_PORT (9341) and
# MOQUI_BROWSER_DEVTOOLS_PORT (9342) the DevTools ports; MOQUI_MD6_EVIDENCE the evidence directory
# (target/android-checks/<date>-md6). The logs are under target/md6-walk.
set -euo pipefail
cd "$(dirname "$0")/.."
started=$(date +%s)
port=${MOQUI_WALK_PORT:-18301}
relay=$((port + 10))
port2=$((port + 100))
devtools=${MOQUI_DEVTOOLS_PORT:-9341}
browser_devtools=${MOQUI_BROWSER_DEVTOOLS_PORT:-9342}
package_opt=--${MOQUI_WALK_PACKAGE:-release}
apk=${MOQUI_MOBILE_APK:-crates/moqui-mobile/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk}
evidence=${MOQUI_MD6_EVIDENCE:-target/android-checks/$(date +%Y-%m-%d)-md6}
sdk=${ANDROID_HOME:-$HOME/Android/Sdk}
adb_bin=$sdk/platform-tools/adb
out=target/md6-walk
app=org.moqui.mobile
[ -x "$adb_bin" ] || { echo "no adb in $sdk (ANDROID_HOME)" >&2; exit 1; }
serial=${ANDROID_SERIAL:-$("$adb_bin" devices | sed -n 's/^\([^[:space:]]*\)[[:space:]]*device$/\1/p' | head -1)}
[ -n "$serial" ] || { echo "no device: ./moq android emulator" >&2; exit 1; }
case "$serial" in
emulator-*) ;;
*)
    [ "${MOQUI_WALK_ANY_DEVICE:-${MOQUI_MD6_ANY_DEVICE:-}}" = 1 ] || {
        echo "$serial is not an emulator: the walk wipes the app's data, turns the network off and on, sets a screen lock" \
            "and forces Doze; MOQUI_WALK_ANY_DEVICE=1 runs it there all the same" >&2
        exit 1
    }
    ;;
esac
[ -f "$apk" ] || { echo "no APK at $apk: ./moq android build --target x86_64 --apk" >&2; exit 1; }
[ -d runtime/components/addon/mr-boss ] || { echo "no mr-boss in runtime/components/addon (./moq component-get mr-boss)" >&2; exit 1; }
[ -d runtime/components/addon/mr-mantle ] || { echo "no mr-mantle in runtime/components/addon (./moq component-get mr-mantle)" >&2; exit 1; }
chromium=${MOQUI_CHROMIUM:-}
if [ -z "$chromium" ]; then
    if [ -x runtime/chromium/chrome ]; then
        chromium=runtime/chromium/chrome
    else
        chromium=$(command -v chromium || command -v chromium-browser || command -v google-chrome || true)
    fi
fi
[ -n "$chromium" ] && [ -x "$chromium" ] || { echo "no Chromium: ./moq chromium-download, or set MOQUI_CHROMIUM" >&2; exit 1; }
python=(python3 -P)
"${python[@]}" -c '' 2>/dev/null || python=(python3)
"${python[@]}" -c 'import websocket' 2>/dev/null || { echo "python3 needs websocket-client (pip install websocket-client)" >&2; exit 1; }
media_host=$(ip -4 route get 1.1.1.1 2>/dev/null | sed -n 's/.* src \([0-9.]*\).*/\1/p')
[ -n "$media_host" ] || { echo "no host IPv4 address for call media" >&2; exit 1; }
# fd 3 and 4 (the servers' standard input, below) closed for each child, so none holds them open past this script
adb() { "$adb_bin" -s "$serial" "$@" 3>&- 4>&-; }
elapsed() { echo "$(($(date +%s) - started))"; }

rm -rf "$out"
mkdir -p "$out/one" "$out/two" "$evidence"
serve() { # serve <dir> <port>: a fixture server, its standard input the pipe <dir>/stdin
    mkfifo "$1/stdin"
    moqui_conf__email_client__capture_sends=true moqui_conf__media_server__enabled=true \
    moqui_conf__media_server__host="$media_host" moqui_conf__media_server__port="$(($2 + 2))" moqui_conf__calls__direct_path=false \
        ./moq test "$package_opt" --nobuild mr-boss --acceptance --spec MobileAndroidFixtures --db snapshot \
        --serve "127.0.0.1:$2" --ready-file "$1/ready" <"$1/stdin" >"$1/server.log" 2>&1 &
}
echo "== the servers: moqui test mr-boss --acceptance --spec MobileAndroidFixtures --serve 127.0.0.1:$port and :$port2" >&2
serve "$out/one" "$port"
server1=$!
exec 3>"$out/one/stdin"
serve "$out/two" "$port2"
server2=$!
exec 4>"$out/two/stdin"
echo pass >"$out/relay.mode"
"${python[@]}" scripts/android_drop_relay.py "$relay" "$port" "$out/relay.mode" >"$out/relay.log" 2>&1 3>&- 4>&- &
relay_pid=$!
browser=
# however the script ends: the lock cleared, the network on, Doze unforced, the app force-stopped, Chromium and the relay
# ended, the forwards gone, and the servers stopped by the end of their standard input, else by SIGTERM and SIGKILL
cleanup() {
    trap '' INT TERM HUP
    exec 3>&- 4>&-
    adb shell locksettings clear --old 1111 >/dev/null 2>&1 || true
    adb shell cmd connectivity airplane-mode disable >/dev/null 2>&1 || true
    adb shell svc wifi enable >/dev/null 2>&1 || true
    adb shell svc data enable >/dev/null 2>&1 || true
    adb shell dumpsys deviceidle unforce >/dev/null 2>&1 || true
    adb shell am force-stop "$app" >/dev/null 2>&1 || true
    [ -z "$browser" ] || kill "$browser" 2>/dev/null || true
    kill "$relay_pid" 2>/dev/null || true
    adb reverse --remove "tcp:$relay" >/dev/null 2>&1 || true
    adb reverse --remove "tcp:$port2" >/dev/null 2>&1 || true
    adb forward --remove "tcp:$devtools" >/dev/null 2>&1 || true
    for server in "$server1" "$server2"; do
        for _ in $(seq 1 30); do
            kill -0 "$server" 2>/dev/null || break
            sleep 1
        done
        kill "$server" 2>/dev/null || true
        sleep 2
        kill -KILL "$server" 2>/dev/null || true
        wait "$server" 2>/dev/null || true
    done
}
trap cleanup EXIT
trap 'exit 1' INT TERM HUP
for dir in "$out/one" "$out/two"; do
    for _ in $(seq 1 1800); do
        [ -s "$dir/ready" ] && break
        grep -q "Not serving" "$dir/server.log" 2>/dev/null && { tail -30 "$dir/server.log" >&2; echo "FAILED: a server's specs failed" >&2; exit 1; }
        sleep 1
    done
    [ -s "$dir/ready" ] || { echo "FAILED: the server did not start in 30 minutes ($dir/server.log)" >&2; exit 1; }
done
echo "   serving $(head -1 "$out/one/ready") and $(head -1 "$out/two/ready") after $(elapsed) s" >&2

echo "== installing $apk on $serial, its data cleared" >&2
adb shell am force-stop "$app" >/dev/null 2>&1 || true
adb shell pm clear "$app" >/dev/null 2>&1 || true
adb install -r -g "$apk" >/dev/null
adb reverse "tcp:$relay" "tcp:$relay" >/dev/null
adb reverse "tcp:$port2" "tcp:$port2" >/dev/null
adb shell am start -W -n "$app/.MainActivity" >/dev/null
{
    echo "device: $(adb shell getprop ro.product.model | tr -d '\r'), Android $(adb shell getprop ro.build.version.release | tr -d '\r') (API $(adb shell getprop ro.build.version.sdk | tr -d '\r'))"
    echo "webview: $(adb shell dumpsys package com.google.android.webview | sed -n 's/.*versionName=//p' | head -1 | tr -d '\r')"
    echo "app: $(adb shell dumpsys package "$app" | sed -n 's/.*versionName=//p' | head -1 | tr -d '\r'), git $(git rev-parse --short HEAD) on $(git rev-parse --abbrev-ref HEAD)"
    echo "server: $package_opt, mr-boss $(git -C runtime/components/addon/mr-boss rev-parse --short HEAD 2>/dev/null || echo '?')"
} >"$evidence/device.txt"

echo "== Chromium ($chromium) as md6.peer" >&2
"$chromium" --headless=new --user-data-dir="$PWD/$out/chromium" --remote-debugging-port="$browser_devtools" --no-first-run \
    --no-default-browser-check --use-fake-ui-for-media-stream --use-fake-device-for-media-stream \
    --autoplay-policy=no-user-gesture-required "http://127.0.0.1:$port/Login" 3>&- 4>&- >"$out/chromium.log" 2>&1 &
browser=$!
sleep 3

echo "== the walk (after $(elapsed) s)" >&2
steps=${MOQUI_MD6_STEPS:-sign-in,prep,md4-2,md4-3,md4-4,md4-5,md4-8,md5-1,md5-5,md5-6,md6-5,md6-6,md6-7,md6-11}
upgrade=()
[ -n "${MOQUI_MD6_UPGRADE_APK:-}" ] && { upgrade=(--upgrade-apk "$MOQUI_MD6_UPGRADE_APK"); steps="$steps,sign-in,md6-12"; }
status=0
"${python[@]}" scripts/android-md6.py --serial "$serial" --adb "$adb_bin" --devtools "$devtools" --server "$port" --relay "$relay" \
    --relay-mode "$out/relay.mode" --server2 "$port2" --browser-devtools "$browser_devtools" --evidence "$evidence" \
    --server-log "$out/one/server.log" --steps "$steps" --keep-going ${upgrade[@]+"${upgrade[@]}"} 3>&- 4>&- || status=$?
cp "$out/one/server.log" "$evidence/server-one.log" 2>/dev/null || true
cp "$out/two/server.log" "$evidence/server-two.log" 2>/dev/null || true
if [ "$status" -ne 0 ]; then
    echo "FAILED: the MD6 walk after $(elapsed) s (its evidence: $evidence, the servers' logs: $out)" >&2
    exit 1
fi
echo "The MD6 walk passed in $(elapsed) s (its evidence: $evidence)" >&2
