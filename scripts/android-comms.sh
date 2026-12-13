#!/usr/bin/env bash
# This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
#
# The Comms checks on the emulator (plans/Testing-Needed.md "Comms on a phone"; docs/ui/Mobile-Client.md, Tests), with a
# server, a relay and three browsers:
#   - the server: mr-boss's acceptance spec CommsAndroidFixtures (a3.droid, a3.peer, a3.third and a3.other, their rooms)
#     run by `moqui test --serve` on a scratch database, with call media on, on 127.0.0.1:$port;
#   - the relay (scripts/android_drop_relay.py) on 127.0.0.1:$relay to the server, which the app uses through `adb
#     reverse`: it cuts every connection for offline, which airplane mode alone does not (adb's own channel carries the
#     app's connection);
#   - the app: the debug APK installed with its runtime permissions granted and its data cleared, started, and signed in
#     as a3.droid;
#   - three Chromiums with fake media devices: a3.peer (the other person), a3.droid (the user's desktop) and a3.third (a
#     second caller);
#   - the walk: scripts/android-comms.py, its steps (all by default, or MOQUI_COMMS_STEPS, comma-separated; `hold` starts
#     everything, prints the walk's command and waits, for running steps by hand).
# Not part of ./moq test-all or accept-all; run it when asked or when the walk changes:
#   ./moq android emulator && ./moq android build --target x86_64 --apk
#   scripts/android-comms.sh
# It wipes the app's data (pm clear), turns airplane mode, Wi-Fi and data off and on, sets and clears a screen lock (PIN
# 1111), forces Doze, sets do not disturb, reboots the device for the reboot case and pushes pictures to its storage: so
# it runs on an emulator (a serial emulator-*) only, and on another device only with MOQUI_WALK_ANY_DEVICE=1. The
# notification and ring checks need the UnifiedPush distributor ntfy installed and opened once (it registers the app's
# endpoint at ntfy.sh, so the emulator needs the internet).
# ANDROID_SERIAL names the device; MOQUI_MOBILE_APK the APK; MOQUI_WALK_PORT the server's port (18501; the relay is it +
# 10, the call media it + 2); MOQUI_WALK_PACKAGE the moq package of the server binary (debug by default); MOQUI_CHROMIUM
# the browser; MOQUI_DEVTOOLS_PORT (9351) the app's DevTools port, the browsers' the next three; MOQUI_COMMS_EVIDENCE the
# evidence directory (target/android-checks/<date>-comms); MOQUI_WALK_NTFY the port of a local ntfy server on this machine
# (`ntfy serve --listen-http 127.0.0.1:<port> --base-url http://localhost:<port>`), which the ntfy app has as its default
# server, reached through `adb reverse`: the server may then push to it (push/web@allow-loopback, for this run only) and
# the debug app takes its plain-http endpoint, in place of ntfy.sh and its daily limit. The logs are under
# target/comms-walk.
set -euo pipefail
cd "$(dirname "$0")/.."
started=$(date +%s)
port=${MOQUI_WALK_PORT:-18501}
relay=$((port + 10))
devtools=${MOQUI_DEVTOOLS_PORT:-9351}
package_opt=--${MOQUI_WALK_PACKAGE:-debug}
apk=${MOQUI_MOBILE_APK:-crates/moqui-mobile/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk}
evidence=${MOQUI_COMMS_EVIDENCE:-target/android-checks/$(date +%Y-%m-%d)-comms}
sdk=${ANDROID_HOME:-$HOME/Android/Sdk}
adb_bin=$sdk/platform-tools/adb
out=target/comms-walk
app=org.moqui.mobile
[ -x "$adb_bin" ] || { echo "no adb in $sdk (ANDROID_HOME)" >&2; exit 1; }
serial=${ANDROID_SERIAL:-$("$adb_bin" devices | sed -n 's/^\([^[:space:]]*\)[[:space:]]*device$/\1/p' | head -1)}
[ -n "$serial" ] || { echo "no device: ./moq android emulator" >&2; exit 1; }
case "$serial" in
emulator-*) ;;
*)
    [ "${MOQUI_WALK_ANY_DEVICE:-}" = 1 ] || {
        echo "$serial is not an emulator: the walk wipes the app's data, turns the network off and on, sets a screen lock," \
            "forces Doze and reboots it; MOQUI_WALK_ANY_DEVICE=1 runs it there all the same" >&2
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
# fd 3 (the server's standard input, below) closed for each child, so none holds it open past this script
adb() { "$adb_bin" -s "$serial" "$@" 3>&-; }
elapsed() { echo "$(($(date +%s) - started))"; }

rm -rf "$out"
mkdir -p "$out" "$evidence"
mkfifo "$out/stdin"
echo "== the server: moqui test mr-boss --acceptance --spec CommsAndroidFixtures --serve 127.0.0.1:$port" >&2
ntfy_port=${MOQUI_WALK_NTFY:-}
server_env=()
[ -z "$ntfy_port" ] || server_env=(moqui_conf__push__web__allow_loopback=true)
env ${server_env[@]+"${server_env[@]}"} moqui_conf__media_server__enabled=true moqui_conf__media_server__host="$media_host" \
moqui_conf__media_server__port="$((port + 2))" moqui_conf__calls__direct_path=false \
    ./moq test "$package_opt" --nobuild mr-boss --acceptance --spec CommsAndroidFixtures --db snapshot \
    --serve "127.0.0.1:$port" --ready-file "$out/ready" <"$out/stdin" >"$out/server.log" 2>&1 &
server=$!
exec 3>"$out/stdin"
echo pass >"$out/relay.mode"
"${python[@]}" scripts/android_drop_relay.py "$relay" "$port" "$out/relay.mode" >"$out/relay.log" 2>&1 3>&- &
relay_pid=$!
browsers=()
# however the script ends: the lock and do not disturb cleared, the network on, Doze unforced, the app force-stopped,
# the browsers and the relay ended, the forwards gone, and the server stopped by the end of its standard input, else by
# SIGTERM and SIGKILL
cleanup() {
    trap '' INT TERM HUP
    exec 3>&-
    adb shell locksettings clear --old 1111 >/dev/null 2>&1 || true
    adb shell cmd notification set_dnd off >/dev/null 2>&1 || true
    adb shell cmd connectivity airplane-mode disable >/dev/null 2>&1 || true
    adb shell svc wifi enable >/dev/null 2>&1 || true
    adb shell svc data enable >/dev/null 2>&1 || true
    adb shell dumpsys deviceidle unforce >/dev/null 2>&1 || true
    adb shell am force-stop "$app" >/dev/null 2>&1 || true
    for b in ${browsers[@]+"${browsers[@]}"}; do kill "$b" 2>/dev/null || true; done
    kill "$relay_pid" 2>/dev/null || true
    adb reverse --remove "tcp:$relay" >/dev/null 2>&1 || true
    [ -z "$ntfy_port" ] || adb reverse --remove "tcp:$ntfy_port" >/dev/null 2>&1 || true
    for p in 0 1 2 3; do adb forward --remove "tcp:$((devtools + p))" >/dev/null 2>&1 || true; done
    for _ in $(seq 1 30); do
        kill -0 "$server" 2>/dev/null || break
        sleep 1
    done
    kill "$server" 2>/dev/null || true
    sleep 2
    kill -KILL "$server" 2>/dev/null || true
    wait "$server" 2>/dev/null || true
}
trap cleanup EXIT
trap 'exit 1' INT TERM HUP
for _ in $(seq 1 1800); do
    [ -s "$out/ready" ] && break
    grep -q "Not serving" "$out/server.log" 2>/dev/null && { tail -30 "$out/server.log" >&2; echo "FAILED: the server's specs failed" >&2; exit 1; }
    sleep 1
done
[ -s "$out/ready" ] || { echo "FAILED: the server did not start in 30 minutes ($out/server.log)" >&2; exit 1; }
echo "   serving $(head -1 "$out/ready") after $(elapsed) s" >&2

echo "== installing $apk on $serial, its data cleared" >&2
adb shell am force-stop "$app" >/dev/null 2>&1 || true
adb shell pm clear "$app" >/dev/null 2>&1 || true
adb install -r -g "$apk" >/dev/null
adb reverse "tcp:$relay" "tcp:$relay" >/dev/null
[ -z "$ntfy_port" ] || adb reverse "tcp:$ntfy_port" "tcp:$ntfy_port" >/dev/null
adb shell am start -W -n "$app/.MainActivity" >/dev/null
{
    echo "device: $(adb shell getprop ro.product.model | tr -d '\r'), Android $(adb shell getprop ro.build.version.release | tr -d '\r') (API $(adb shell getprop ro.build.version.sdk | tr -d '\r'))"
    echo "webview: $(adb shell dumpsys package com.google.android.webview | sed -n 's/.*versionName=//p' | head -1 | tr -d '\r')"
    echo "ntfy: $(adb shell dumpsys package io.heckel.ntfy | sed -n 's/.*versionName=//p' | head -1 | tr -d '\r')${ntfy_port:+, a local ntfy server on :$ntfy_port}"
    echo "app: $(adb shell dumpsys package "$app" | sed -n 's/.*versionName=//p' | head -1 | tr -d '\r'), git $(git rev-parse --short HEAD) on $(git rev-parse --abbrev-ref HEAD)"
    echo "server: $package_opt, mr-boss $(git -C runtime/components/addon/mr-boss rev-parse --short HEAD 2>/dev/null || echo '?')"
} >"$evidence/device.txt"

n=0
for who in peer desktop third; do
    n=$((n + 1))
    "$chromium" --headless=new --user-data-dir="$PWD/$out/chromium-$who" --remote-debugging-port="$((devtools + n))" --no-first-run \
        --no-default-browser-check --use-fake-ui-for-media-stream --use-fake-device-for-media-stream \
        --autoplay-policy=no-user-gesture-required "http://127.0.0.1:$port/Login" 3>&- >"$out/chromium-$who.log" 2>&1 &
    browsers+=($!)
done
sleep 3

walk=("${python[@]}" scripts/android-comms.py --serial "$serial" --adb "$adb_bin" --devtools "$devtools" --server "$port"
    --relay "$relay" --relay-mode "$out/relay.mode" --evidence "$evidence" --server-log "$out/server.log" --keep-going)
steps=${MOQUI_COMMS_STEPS:-}
if [ "$steps" = hold ]; then
    echo "== holding (after $(elapsed) s); the walk: ${walk[*]} --steps sign-in,prep,..." >&2
    echo "${walk[*]}" >"$out/walk-command"
    while :; do sleep 60; done
fi
echo "== the walk (after $(elapsed) s)" >&2
status=0
"${walk[@]}" ${steps:+--steps "$steps"} 3>&- || status=$?
cp "$out/server.log" "$evidence/server.log" 2>/dev/null || true
if [ "$status" -ne 0 ]; then
    echo "FAILED: the Comms walk after $(elapsed) s (its evidence: $evidence, the server's log: $out)" >&2
    exit 1
fi
echo "The Comms walk passed in $(elapsed) s (its evidence: $evidence)" >&2
