#!/usr/bin/env bash
# This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
#
# The phone APK's checks on the emulator's own telephony (plans/Testing-Needed.md "Phone role and carrier calls", "SIM
# texts", "SIM sync", "Screening and Recents"; docs/ui/Mobile-Client.md, The phone APK), with a server and a browser:
#   - the server: mr-boss's acceptance spec PhoneAndroidFixtures (a4.phone, its Blocked list, no SIM bridge on) run by
#     `moqui test --serve` on a scratch database, on 127.0.0.1:$port, which the app reaches through `adb reverse`;
#   - the app: the phone APK (org.moqui.phone) installed with its data cleared and no permission granted (the roles ask
#     for them), started and signed in as a4.phone;
#   - a Chromium signed in as a4.phone: "the desktop", where the synced SIM rooms show and texts are written;
#   - the walk: scripts/android-phone.py, its steps (all by default, or MOQUI_PHONE_STEPS, comma-separated; `hold`
#     starts everything, prints the walk's command and waits, for running steps by hand).
# The texts and calls are the emulator's own (`adb emu sms send`, `adb emu gsm call`): no SIM, carrier or push service.
# No step dials an emergency number: the emergency paths are checked by reading the code only.
# Not part of ./moq test-all or accept-all; run it when asked or when the walk changes:
#   ./moq android emulator && ./moq android build --phone --target x86_64 --apk
#   scripts/android-phone.sh
# It wipes the phone APK's data (pm clear), takes the SMS and phone roles from the phone's own apps and gives them back
# at the end, sets and clears a screen lock (PIN 1111) and adds a contact: so it runs on an emulator (a serial
# emulator-*) only, and on another device only with MOQUI_WALK_ANY_DEVICE=1. The regular debug app (org.moqui.mobile)
# is left installed: the two coexist.
# ANDROID_SERIAL names the device; MOQUI_PHONE_APK the APK (the build's output by default, which must be the --phone
# build); MOQUI_WALK_PORT the server's port (18601); MOQUI_WALK_PACKAGE the moq package of the server binary (debug by
# default); MOQUI_CHROMIUM the browser; MOQUI_DEVTOOLS_PORT (9361) the app's DevTools port, the browser's the next;
# MOQUI_PHONE_EVIDENCE the evidence directory (target/android-checks/<date>-a4-phone); MOQUI_WALK_NTFY the port of a
# local ntfy server on this machine (`ntfy serve --listen-http 127.0.0.1:<port> --base-url http://localhost:<port>`),
# which the phone reaches through `adb reverse` and the ntfy app has as its default server: the server may then push to
# it (push/web@allow-loopback, for this run only), and a debug app takes its plain-http endpoint. Without it the push
# steps say they need a push service. The logs are under target/phone-walk.
set -euo pipefail
cd "$(dirname "$0")/.."
started=$(date +%s)
port=${MOQUI_WALK_PORT:-18601}
devtools=${MOQUI_DEVTOOLS_PORT:-9361}
package_opt=--${MOQUI_WALK_PACKAGE:-debug}
apk=${MOQUI_PHONE_APK:-crates/moqui-mobile/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk}
evidence=${MOQUI_PHONE_EVIDENCE:-target/android-checks/$(date +%Y-%m-%d)-a4-phone}
sdk=${ANDROID_HOME:-$HOME/Android/Sdk}
adb_bin=$sdk/platform-tools/adb
out=target/phone-walk
app=org.moqui.phone
[ -x "$adb_bin" ] || { echo "no adb in $sdk (ANDROID_HOME)" >&2; exit 1; }
serial=${ANDROID_SERIAL:-$("$adb_bin" devices | sed -n 's/^\([^[:space:]]*\)[[:space:]]*device$/\1/p' | head -1)}
[ -n "$serial" ] || { echo "no device: ./moq android emulator" >&2; exit 1; }
case "$serial" in
emulator-*) ;;
*)
    [ "${MOQUI_WALK_ANY_DEVICE:-}" = 1 ] || {
        echo "$serial is not an emulator: the walk wipes the app's data, takes the phone's SMS and phone roles, sets a" \
            "screen lock and sends texts and calls with the emulator's console; MOQUI_WALK_ANY_DEVICE=1 runs it there all" \
            "the same" >&2
        exit 1
    }
    ;;
esac
[ -f "$apk" ] || { echo "no APK at $apk: ./moq android build --phone --target x86_64 --apk" >&2; exit 1; }
aapt=$(ls -d "$sdk"/build-tools/*/ 2>/dev/null | sort -V | tail -1)aapt2
if [ -x "$aapt" ]; then
    built=$("$aapt" dump badging "$apk" 2>/dev/null | sed -n "s/^package: name='\([^']*\)'.*/\1/p")
    [ "$built" = "$app" ] || { echo "$apk is $built, not the phone APK $app: ./moq android build --phone --target x86_64 --apk" >&2; exit 1; }
fi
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
# fd 3 (the server's standard input, below) closed for each child, so none holds it open past this script
adb() { "$adb_bin" -s "$serial" "$@" 3>&-; }
elapsed() { echo "$(($(date +%s) - started))"; }
sms_holder=$(adb shell cmd role get-role-holders android.app.role.SMS | tr -d '\r' | head -1)
dialer_holder=$(adb shell cmd role get-role-holders android.app.role.DIALER | tr -d '\r' | head -1)

rm -rf "$out"
mkdir -p "$out" "$evidence"
mkfifo "$out/stdin"
echo "== the server: moqui test mr-boss --acceptance --spec PhoneAndroidFixtures --serve 127.0.0.1:$port" >&2
ntfy_port=${MOQUI_WALK_NTFY:-}
server_env=()
[ -z "$ntfy_port" ] || server_env=(moqui_conf__push__web__allow_loopback=true)
env ${server_env[@]+"${server_env[@]}"} ./moq test "$package_opt" --nobuild mr-boss --acceptance --spec PhoneAndroidFixtures --db snapshot \
    --serve "127.0.0.1:$port" --ready-file "$out/ready" <"$out/stdin" >"$out/server.log" 2>&1 &
server=$!
exec 3>"$out/stdin"
browsers=()
# however the script ends: no call left, the lock cleared, the network on, the phone's own apps holding the SMS and
# phone roles again (as they did before), the app force-stopped, the browser ended, the forwards gone, and the server
# stopped by the end of its standard input, else by SIGTERM and SIGKILL
cleanup() {
    trap '' INT TERM HUP
    exec 3>&-
    for call in $(adb emu gsm list 2>/dev/null | sed -n 's/.* \([0-9+]\{3,\}\)$/\1/p'); do adb emu gsm cancel "$call" >/dev/null 2>&1 || true; done
    adb shell locksettings clear --old 1111 >/dev/null 2>&1 || true
    adb shell cmd connectivity airplane-mode disable >/dev/null 2>&1 || true
    adb shell svc wifi enable >/dev/null 2>&1 || true
    adb shell svc data enable >/dev/null 2>&1 || true
    [ -z "$sms_holder" ] || adb shell cmd role add-role-holder android.app.role.SMS "$sms_holder" >/dev/null 2>&1 || true
    [ -z "$dialer_holder" ] || adb shell cmd role add-role-holder android.app.role.DIALER "$dialer_holder" >/dev/null 2>&1 || true
    adb shell am force-stop "$app" >/dev/null 2>&1 || true
    for b in ${browsers[@]+"${browsers[@]}"}; do kill "$b" 2>/dev/null || true; done
    adb reverse --remove "tcp:$port" >/dev/null 2>&1 || true
    [ -z "$ntfy_port" ] || adb reverse --remove "tcp:$ntfy_port" >/dev/null 2>&1 || true
    for p in 0 1; do adb forward --remove "tcp:$((devtools + p))" >/dev/null 2>&1 || true; done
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

echo "== installing $apk on $serial, its data cleared, no permission granted" >&2
adb shell am force-stop "$app" >/dev/null 2>&1 || true
adb shell pm clear "$app" >/dev/null 2>&1 || true
adb install -r "$apk" >/dev/null
adb reverse "tcp:$port" "tcp:$port" >/dev/null
[ -z "$ntfy_port" ] || adb reverse "tcp:$ntfy_port" "tcp:$ntfy_port" >/dev/null
{
    echo "device: $(adb shell getprop ro.product.model | tr -d '\r'), Android $(adb shell getprop ro.build.version.release | tr -d '\r') (API $(adb shell getprop ro.build.version.sdk | tr -d '\r'))"
    echo "webview: $(adb shell dumpsys package com.google.android.webview | sed -n 's/.*versionName=//p' | head -1 | tr -d '\r')"
    echo "sim: $(adb shell getprop gsm.sim.operator.alpha | tr -d '\r'), roles before: SMS $sms_holder, phone $dialer_holder"
    echo "app: $app $(adb shell dumpsys package "$app" | sed -n 's/.*versionName=//p' | head -1 | tr -d '\r'), git $(git rev-parse --short HEAD) on $(git rev-parse --abbrev-ref HEAD)"
    echo "server: $package_opt, mr-boss $(git -C runtime/components/addon/mr-boss rev-parse --short HEAD 2>/dev/null || echo '?')"
} >"$evidence/device.txt"

"$chromium" --headless=new --user-data-dir="$PWD/$out/chromium-desktop" --remote-debugging-port="$((devtools + 1))" --no-first-run \
    --no-default-browser-check "http://127.0.0.1:$port/Login" 3>&- >"$out/chromium-desktop.log" 2>&1 &
browsers+=($!)
sleep 3

walk=("${python[@]}" scripts/android-phone.py --serial "$serial" --adb "$adb_bin" --devtools "$devtools" --server "$port"
    --evidence "$evidence" --server-log "$out/server.log" --sms-holder "$sms_holder" --dialer-holder "$dialer_holder" ${ntfy_port:+--ntfy "$ntfy_port"} --keep-going)
steps=${MOQUI_PHONE_STEPS:-}
if [ "$steps" = hold ]; then
    echo "== holding (after $(elapsed) s); the walk: ${walk[*]} --steps sign-in,..." >&2
    echo "${walk[*]}" >"$out/walk-command"
    while :; do sleep 60; done
fi
echo "== the walk (after $(elapsed) s)" >&2
status=0
"${walk[@]}" ${steps:+--steps "$steps"} 3>&- || status=$?
cp "$out/server.log" "$evidence/server.log" 2>/dev/null || true
if [ "$status" -ne 0 ]; then
    echo "FAILED: the phone walk after $(elapsed) s (its evidence: $evidence, the server's log: $out)" >&2
    exit 1
fi
echo "The phone walk passed in $(elapsed) s (its evidence: $evidence)" >&2
