# Android native screen share acceptance walk

This walk checks that Chromium receives a native Android screen share. It checks fresh frames
in portrait and landscape, cleanup after Stop and leave, and a screen share in an SFrame call.
Run it separately from the regression suite.

## Run it with the script

`scripts/android-screen-share.sh` does all the steps below. It starts the server, installs the APK,
starts a Chromium, signs in both users, and runs the walk twice. It runs on an emulator only.

```bash
./moq android emulator
./moq android build --target x86_64 --apk
./moq build
scripts/android-screen-share.sh
```

The script header lists the variables that change ports, the media host, the APK, the browser and
the number of passes. Output goes to `target/screen-share-walk/`. Use the manual steps below to
debug one step.

## Set up the fixture

Use a reserved Pixel 8 emulator and a debug APK from the same revision as the RTC-enabled server.
Grant app permissions when you install the APK on the test emulator. Choose free ports.
Set `media_host` to a host IPv4 address that Chromium and the emulator can reach over UDP.
Use an Android System WebView and Chromium that support `RTCRtpScriptTransform` for SFrame.
Start the app with an active default network (Wi-Fi or mobile data). On WebView 124, an app started
without one gathers no ICE candidates even after the network returns, until it is force-stopped and reopened.

Use a fresh directory under the repository's ignored `target/` for the server. Run these commands from the repository root.

```bash
export MOQUI_RUNTIME="$PWD/target/screen-share-walk"
export MOQUI_WALK_PORT=18120
mkdir -p "$MOQUI_RUNTIME/components"
cp -r runtime/conf "$MOQUI_RUNTIME/"
ln -s "$PWD/runtime/components/base" "$MOQUI_RUNTIME/components/base"
ln -s "$PWD/runtime/components/dev" "$MOQUI_RUNTIME/components/dev"
./moq load --debug --nobuild
export moqui_conf__media_server__enabled=true
export moqui_conf__media_server__host="$media_host"
export moqui_conf__media_server__port=18122
export moqui_conf__calls__direct_path=false
./moq test --debug --nobuild basic-comms --spec CallClientFixtures --db existing \
    --serve "127.0.0.1:$MOQUI_WALK_PORT" 2>&1 | tee "$MOQUI_RUNTIME/server.log"
```

Wait for the server's `Serving` line. Use `--db existing` only with the disposable runtime.

## Prepare the pages

1. Set `ANDROID_SERIAL` to the reserved emulator.
2. Reverse the server port with adb. UDP media uses the host address.
3. Open the debug app. Sign in to `http://localhost:18120` as `calls.client.b` in personal device mode.
4. Keep the main Android shell open. Forward its DevTools socket.
5. Launch a dedicated Chromium profile. Sign in as `calls.client.c`.
6. Open `/qapps/BasicComms/Calls` in that profile. Both fixture users use `Meadow-quartz-43!`.

```bash
adb -s "$ANDROID_SERIAL" reverse "tcp:$MOQUI_WALK_PORT" "tcp:$MOQUI_WALK_PORT"
# Forward after the app opens.
app_pid=$(adb -s "$ANDROID_SERIAL" shell pidof org.moqui.mobile)
adb -s "$ANDROID_SERIAL" forward --no-rebind tcp:9321 "localabstract:webview_devtools_remote_$app_pid"

chromium --user-data-dir="$MOQUI_RUNTIME/chromium" --remote-debugging-port=9322 \
    --use-fake-ui-for-media-stream --use-fake-device-for-media-stream \
    "http://localhost:$MOQUI_WALK_PORT/qapps/BasicComms/Calls"
```

## Run the walk twice

Install the Python 3 package `websocket-client`. The walk temporarily sets `PROJECT_MEDIA`
and locks rotation on the reserved emulator. It restores both settings on exit.

```bash
set -o pipefail
mkdir -p target/android-checks/screen-share
for pass in 1 2; do
    python3 -B scripts/android-screen-share.py --serial "$ANDROID_SERIAL" \
        --app-devtools 9321 --browser-devtools 9322 \
        --browser-origin "http://localhost:$MOQUI_WALK_PORT" \
        --out "target/android-checks/screen-share/pass-$pass" \
        2>&1 | tee "target/android-checks/screen-share/pass-$pass.log" || break
done
```

Both runs must print `PASS android-screen-share` on the same APK and server revision. Keep the logs,
screenshots, APK and server revisions, and Android version. If a step fails, keep logcat
and the server log from the run. Review the evidence before publishing it.

Remove the adb forward and reverse, close Chromium, and stop the fixture.
