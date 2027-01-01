# moqui-mobile

The mobile app: the client of an MR Moqui server in a [Tauri](https://tauri.app) app on the platform's WebView, Android
first (MD6 in [Mobile-Desktop](../../plans/archive/Mobile-Desktop.md)). It is the desktop app's client mode on a phone: the
bundled shell opens with no network, each account's data is kept in a store for offline use, and what is queued is
sent when the server can be reached. How it works on Android is [docs/ui/Mobile-Client.md](../../docs/ui/Mobile-Client.md).

- **Code:** `src/` is the phone's part: one webview (`host.rs`), the schemes on Android's WebView (`scheme.rs`), the
  Keystore key store (`keystore.rs`, `android.rs` and `gen/android/.../KeyVault.kt`; the vault's device memory key is a
  third Keystore key that opens only after the lock screen or a biometric), its own commands
  (`commands.rs`), the page bridge (`bridge.js`), the lifecycle (`lib.rs`), and the incoming call on a locked phone
  (`calls.rs`, `native.rs` and the Kotlin `CallManager`, `CallConnectionService`, `CallService`,
  `IncomingCallActivity`, `Native`, `Push`; [Mobile-Client](../../docs/ui/Mobile-Client.md#the-incoming-call-mt2)),
  what the pages download (`download.rs` and the Kotlin `Downloads`;
  [Mobile-Client](../../docs/ui/Mobile-Client.md#downloads)),
  the outbox sent in the background (`native.rs` and the Kotlin `FlushWorker`, WorkManager), and the phone's dialer and
  contacts through the app (`dial.rs` and the Kotlin `DialAccount`, `PhoneBook`;
  [Mobile-Client](../../docs/ui/Mobile-Client.md#the-phones-dialer-and-contacts)), and the native screen share in a
  call, a str0m leg the page signals for (`screen.rs` and the Kotlin `ScreenShare`, `ScreenRules`;
  [Mobile-Client](../../docs/ui/Mobile-Client.md#sharing-the-screen-in-a-call)), and a live location share sent from
  the phone, also in the background, by a foreground service of type location (`location.rs` and the Kotlin
  `LocationShare`, `LocationRules`; [Mobile-Client](../../docs/ui/Mobile-Client.md#live-location)), and the account's
  own mesh radio over USB (usb-serial-for-android) and Bluetooth LE, its device I/O in Kotlin and its codec in Rust
  (`radio.rs` and the Kotlin `MeshRadio`, `MeshRules`; [Mobile-Client](../../docs/ui/Mobile-Client.md#the-mesh-radio)),
  and the phone APK's plugins seen from the app (`sim.rs`: their host, the `sim_*` commands' work, their pushes and
  the `/sim` link; `screening.rs`: the phone's copy of the Blocked list; [The phone APK](#the-phone-apk)), and
  dictation and reading aloud on the phone in a build with the `speech` feature (`speech.rs`; [Speech on this
  device](#speech-on-this-device)), and the shell's own telemetry at the server's level (the Kotlin `Measure`,
  `MeasureRules` and `native.rs` `telemetry_settings`; [Mobile-Client](../../docs/ui/Mobile-Client.md#telemetry)).
  The rest is shared with the desktop
  app: [moqui-client](../moqui-client/README.md) and [moqui-client-tauri](../moqui-client-tauri/README.md).
- **The shell** is the desktop's (`crates/moqui-desktop/shell`), staged by `./moq android` into
  `target/mobile-shell` and embedded as the app's Tauri assets (`frontendDist`). A build without it (`cargo test`)
  gets a placeholder page.
- **`client-conf.xml`**: the build's `<client-conf>`, read at build time. `MOQUI_CLIENT_CONF` names another file
  (absolute, or relative to this crate), so a build can use its own conf with no change to a tracked file.
- **The version** is this crate's (`Cargo.toml`), which `./moq android` passes to the Tauri CLI; release builds are in
  [Build-Test](../../docs/Build-Test.md#release-builds), and signing one of your own, and Google Play, in
  [Signed-Builds](../../docs/Signed-Builds.md#android). The project's own are development builds.
- **Tauri** 3.0.0-alpha.7, the desktop app's, on `tauri-runtime-wry`. The TLS verifier is
  `rustls_platform_verifier::android::init_with_env` in the app's setup, its Kotlin component a Maven artifact in
  `gen/android/app/build.gradle.kts`; when it fails the app makes no request and answers from the store.
- **`gen/android`** is the Gradle project `cargo tauri android init` made, kept in git with the app's changes (the
  verifier's artifact, `KeyVault.kt`, the SSO intent filter, no backup, the window insets and Android's back asking
  the page first in `MainActivity.kt`, the ProGuard rules); its `.gitignore` files leave out what the Tauri CLI writes
  on each build.
- **Firebase** (native push) is in the build only with `gen/android/app/google-services.json`, the Firebase
  project's, which git ignores; without it FCM is off and the app still builds. It is for custom builds: the project's own
  have none ([Build-Test](../../docs/Build-Test.md#release-builds)). Debug builds take a ring from adb
  (`DebugRingReceiver`, [Mobile-Client](../../docs/ui/Mobile-Client.md#the-incoming-call-mt2)). The chat's pushes are
  sealed to each account's own push keys and shown by Kotlin with no WebView; UnifiedPush (a phone without Google Play)
  is always in ([Chat
  notifications](../../docs/ui/Mobile-Client.md#chat-notifications)).
- **`patches/wry`**: wry with Tauri's scripts and IPC for the main frame of the app's own origins only, through
  `[patch.crates-io]` ([patches/README.md](patches/README.md)).

The crate is not a member of the repository's workspace. Its `Cargo.lock` is committed, with the repository's
versions of the crates they share (`./moq update-app-locks` brings them in after the repository's lock changes, and
`crates/moqui-client/tests/app_workspaces.rs` fails until it does), and `.cargo/config.toml` builds it into the
repository's `target/`, so a `cargo clean` at the root cleans it too. The Gradle output in `gen/android` (`app/build`, `.gradle`) is Gradle's own.
`./moq clean-mobile` removes the app's build output alone (its cargo units and Android targets, the Gradle output
and what the Tauri CLI writes in `gen/`) and keeps the server's build and `gen/android`'s local and signing files.

## Run

Needs the Android SDK, a JDK 17 or later, the Tauri CLI of the desktop app and the Rust targets
([Build-Test](../../docs/Build-Test.md#android-app)):

```sh
./moq android emulator                        # start the moqui-36 AVD in a hidden window (--window shows it)
./moq android dev                             # build, install and run on the emulator, or on a phone over adb
./moq android build --target x86_64 --apk     # a debug APK under gen/android/app/build/outputs/apk
./moq android build --release                 # an AAB and APKs, with the development key or your own (./moq signing)
adb reverse tcp:8080 tcp:8080                 # the loopback HTTP server from Build-Test as the app's http://localhost:8080
adb logcat -s moqui-mobile                    # the app's log
```

## Another app

One build can open one app as its home: `start-path` in the build's `<client-conf>`
([Desktop-Client](../../docs/ui/Desktop-Client.md#device-modes-and-client-conf)). A second APK, with its own package id,
name and icon, installs beside the main app. Set these when you build, in the environment or, for the id, the name, the
icon and the signing key, in the settings file of [`./moq signing`](../../docs/Signed-Builds.md#set-it-up):

| Variable | What |
|---|---|
| `MOQUI_CLIENT_CONF` | the build's client-conf file, with `start-path` (for example `/apps/feed`) |
| `MOQUI_ANDROID_APP_ID` | the Android `applicationId` (default `org.moqui.mobile`) |
| `MOQUI_ANDROID_APP_LABEL` | the name under the icon and in the task list (default the `app_name` string in a debug build; in a release build "MR Moqui Dev" with a development key, else "MR Moqui") |
| `MOQUI_ANDROID_RES` | an Android `res` directory that overrides the main one, for the launcher icon (`mipmap-*/ic_launcher*`) |
| `MOQUI_ANDROID_EXTENSION` | a directory of native code and assets built into the app, absolute path (none by default; [A native extension](#a-native-extension)) |
| `MOQUI_ANDROID_LINK_HOSTS` | web hosts whose links the app opens, apart by commas (none by default; [Links to the app](#links-to-the-app)) |
| `MOQUI_ANDROID_TELEMETRY_KEY` | the ingest key the app sends its crashes, ANRs and slow frames with (none by default, and then it sends none; [Telemetry](../../docs/ui/Mobile-Client.md#telemetry)). Anyone with the APK can read it |
| `MOQUI_ANDROID_TELEMETRY_ENDPOINT` | an https receiver for them (default: the server of the current account) |
| `MOQUI_ANDROID_CALLS` | `false` for an app with no calls: nothing calls need (microphone, notifications) is asked at sign-in; each feature asks for what it uses (default `true`) |

```sh
cat > ~/feed-conf.xml <<'XML'
<client-conf device-mode="choose" start-path="/apps/feed"/>
XML
MOQUI_CLIENT_CONF=~/feed-conf.xml MOQUI_ANDROID_APP_ID=org.example.feed MOQUI_ANDROID_APP_LABEL=Feed \
  MOQUI_ANDROID_RES=$HOME/feed-res ./moq android build --release
```

Do not change the Tauri `identifier`: the Kotlin package and the Rust glue use `org.moqui.mobile`. Limits:

- Both apps take the `org.moqui.mobile:` links (SSO, rooms, calls), so Android can ask which app opens one.
- Native push needs the new package id in `google-services.json`. Push registration still names `org.moqui.mobile`.
- `./moq android dev` starts `org.moqui.mobile`, so use `build` and `adb install` for the other app.

### A native extension

A build with `MOQUI_ANDROID_EXTENSION` adds features of its own to the app, beside an entry page of its own
(`MOQUI_ANDROID_SHELL`, a directory with an `index.html`). The directory holds:

| Path | What |
|---|---|
| `java/` | Kotlin or Java sources, with `org.moqui.mobile.ShellExtension(activity: MainActivity)` and its `attach(view: WebView)`, called once as the app's WebView is made |
| `assets/` | files for the APK's assets (`.onnx` ones are stored uncompressed) |
| `rules.pro` | R8 rules for the release build (an empty file when there are none) |
| `*.aar` | libraries it uses |
| `AndroidManifest.xml` | permissions, services and receivers of its own, merged into the app's manifest (optional) |

Its `MOQUI_ANDROID_RES` can name a button on the location sharing notification with the string
`location_notification_action`. The button opens the app's activity with the action
`org.moqui.mobile.LOCATION_EXTRA`, for the extension to act on (`addOnNewIntentListener`). With a button, the
notification uses a silent channel of default importance, so it also shows on the lock screen. Native code that already
has the person's deliberate act (a button held down on a native screen) can call `LocationShare.consentHeld(share,
untilMs)` with a server-confirmed `Sent`. Only the next matching start within a minute can skip the second question.
The account, share, audience and version, precision, trail and duration must match. Stop or sign-out cancels it. The string
`location_fix_filter` can name a class of the extension that implements `LocationFixFilter`: each fix the sharing
service keeps for a share goes through it first, also after a phone restart with no page open. It answers the fix to
send (a privacy zone's point, say) or none. A missing or failing configured filter, invalid position or changed timestamp drops the fix.

Without it the build takes `src/noExtension/java`, whose `ShellExtension` does nothing. The extension runs as the app:
it has the app's permissions and data, and the WebView that shows the shell and every server's pages. A bridge it adds
to that WebView can be called from all of them unless it checks the page. Build in only code you trust.

### Links to the app

A build with `MOQUI_ANDROID_LINK_HOSTS` (for example `example.com,www.example.com`), `MOQUI_ANDROID_LINK_SCHEMES`
(for example `myapp`), or both, takes links to those hosts and with those schemes:

- Android offers the app for an http or https link to one of the hosts, and for a link with one of the schemes ("Open
  with").
- A shared text's first such link opens as that link; any other shared text goes to the shell's Share to
  ([Share and autofill](#share-and-autofill)).
- The link goes to the server page, not to the browser. The page takes it with `moquiDesktop.links.on(fn)`: `fn`
  gets each link's URL, also the links that came before the page loaded (at most 4 are kept).
- The page opens the link itself. For a web link the app checks only the scheme (http or https), the host (exactly
  one of the list), the port and that the link has no user or password; for a custom scheme, that it is one of the
  list. Any app can claim a custom scheme, so the page treats the link as untrusted input.
- `moquiDesktop.openExternal(url)` never opens a link back in the app: when the app takes the URL, the user's
  default handler opens it if that is another app, or else a chooser without the app.
- Either variable checks its names at build time: a scheme is 2 to 32 letters, digits, `+`, `.` or `-`, starts with a
  letter, and is not http, https, file, content, javascript, data, intent, about, blob or `org.moqui.mobile`.

Without these variables, the app has no such filter and takes no web or custom-scheme link.

### Share and autofill

[Autofill-Tools §3.12](../../plans/archive/Autofill-Tools.md#312-android) (AT7). The Kotlin of both compiles and its rules
have JVM tests (`ShareRules`, `AutofillRules`); it has not yet run on a device (Testing-Needed). Details:
[Mobile-Client](../../docs/ui/Mobile-Client.md#share-and-autofill).

- **Share target:** every build takes text, images and files any app shares (`SEND`, `SEND_MULTIPLE`). Files are copied
  to the cache by `SharedFiles`, from another app's `content:` address only, at most 10 of 20 MB each. They are kept
  (`src/share.rs`), and the shell's Share to offers today's note in Knowledge, a task, a chat room (Chat's draft) and a
  mail for text. For files it offers Files (`capture#File`, in Shared) and, for images that fit, today's note. The app
  sends the files itself (`share_send`) and deletes its copies.
- **Autofill service** (Android 11 and later, where the vault's device memory key opens): `MoquiAutofillService`
  answers the OS one entry, "Sign in with MR Moqui", whose `AutofillActivity` opens the vault from device memory (a
  biometric or the lock screen), lists what the rules allow (`src/autofill.rs` over `moqui_vault::fill::app`: an app by
  its package and signing certificate, a site only from a known browser) and fills the pick. An app with no sign-in
  can be added to one. An item's code goes to the clipboard marked sensitive. The OS's offer to save a sign-in opens
  the same activity to save it as a new item or a matching item's new password.
- **Credential Manager provider** (Android 14 and later): `MoquiCredentialProviderService` offers the vault's
  passwords and passkeys in the OS's sign-in sheet, and saves new ones into an open vault; `CredentialActivity` unlocks
  and answers (`src/passkey.rs`: a browser's origin only from a known browser, an app's passkey only for a site an item
  names it for). Turn it on in Settings › Passwords, passkeys & accounts, and in Chrome with "Autofill using another
  service" ([Mobile-Client](../../docs/ui/Mobile-Client.md#share-and-autofill)).
- **Calls:** the call's notification has Mute or Unmute by the page's microphone (`call_status`); none with
  push-to-talk, whose Hold to talk is on the call's screen.
- The start screen is the whole app: the shell shows no account menu. The server's page must offer sign-out.

## The phone APK

A second build, a direct download and not for Google Play: the default APK plus the phone's SIM texts as Android's
default SMS app and the app as its default phone app ([Comms-Messaging2 §2, §3](../../plans/archive/Comms-Messaging2.md)).
Their Android parts are the libraries of two plugin crates, [tauri-plugin-sim-sms](../tauri-plugin-sim-sms/README.md)
and [tauri-plugin-sim-dialer](../tauri-plugin-sim-dialer/README.md), members of this workspace and optional
dependencies behind the features `sim-sms`, `sim-dialer` and `phone` (both). A build without them merges none of their
libraries, so the default APK asks for no SMS, call log, call or phone-state permission (`android_settings` checks it).
The shell's `sim_*` commands are in every build and answer `{unavailable: true}` without their part.

```sh
./moq android build --phone                   # org.moqui.phone, "MR Moqui Phone"
./moq android build --release --phone         # a release makes both: build --release, then this
```

It takes `MOQUI_ANDROID_PHONE_APP_ID` and `MOQUI_ANDROID_PHONE_APP_LABEL`, else the "Another app" variables
(`MOQUI_ANDROID_APP_ID`, `MOQUI_ANDROID_APP_LABEL`, defaulting to the phone APK's), so it installs beside the default APK, whose id (`MOQUI_ANDROID_DEFAULT_APP_ID`, default
`org.moqui.mobile`) it looks for. Native push needs a client for `org.moqui.phone` in `google-services.json` too.

## Speech on this device

Dictation and reading aloud on the phone by the built-in engine (moqui-ml, with its script engine), on the CPU while
the app is in front: the `speech` feature, **on by default** (about 20 MB in the APK;
[Machine-Learning](../../plans/archive/Machine-Learning.md) §2.10, D40). How it works is
[Mobile-Client](../../docs/ui/Mobile-Client.md#speech-on-this-device), with what it adds to the APK.

```sh
./moq android build --no-speech               # without it (dev --no-speech likewise; --release too)
```

## Test

```sh
./moq test-clients mobile     # the host logic, on the desktop (cd crates/moqui-mobile && cargo test), then the
                              # phone APK's with its plugin crates and speech on the device (cargo test --workspace
                              # --features moqui-mobile/phone,moqui-mobile/speech)
scripts/check-android.sh      # clippy for aarch64-linux-android and x86_64-linux-android
scripts/android-smoke.sh      # on the emulator, when asked: the shell's ready line, a forged notification tap
                              # refused, the frame check, a relaunch
                              # (MOQUI_MOBILE_APK=<a release APK>: what R8 kept for JNI instead of the frame check)
scripts/android-maps-offline.sh   # acceptance MapsOfflinePackage, when asked: a map package downloaded, browsed
                                  # and searched offline, a place saved offline and sent when the network is back
scripts/android-location-share.sh # acceptance LocationShareWalk's phone half, when asked: a live location share
                                  # confirmed in the app's dialog, sent in the background, stopped by its notification
scripts/android-autofill.sh       # when asked: the autofill in Chrome, a save, Share to (a note, Files), the
                                  # Credential Manager provider (a password, a passkey on http://localhost)
```

The Kotlin has JVM tests (`./gradlew :app:testUniversalDebugUnitTest` in `gen/android`) and instrumented tests on
Android. Run `CallTelecomTest`, `DialAccountTest`, `ChatNotificationsTest`, `MediaPlaybackTest` and `PageStorageTest` as described in
[Mobile-Client, Tests](../../docs/ui/Mobile-Client.md#tests).

Run `PageStorageTest` on a disposable app installation. It clears storage for the shared app origin.
