# The mobile client

The Android app ([crates/moqui-mobile](../../crates/moqui-mobile/README.md), MD6 and its first step MT1 in
[Mobile-Desktop](../../plans/archive/Mobile-Desktop.md#android-track-md6)): the desktop app's client of a remote server
([Desktop-Client](Desktop-Client.md)) on a phone. The accounts, device keys, sign-in, the store, the offline answers,
the pushes, the outbox and drafts, the mirror and the device modes are the same code
([moqui-client](../../crates/moqui-client/README.md)), and so are the shell's commands and the schemes' answer
([moqui-client-tauri](../../crates/moqui-client-tauri/README.md)). This page is what differs on Android.

## One webview

Tauri on Android has one webview per activity, so the app has one, `main`, that shows either the bundled shell
(`http://moqui-shell.localhost`) or a page of the current account's server (`http://moqui-app.localhost`, the server's
own `/qapps`), never both:

- **A server page** opens in the same webview (the shell's `openRemote`, a link to a server path); it has a small button
  at the bottom left back to the shell (`moquiDesktop.backToShell`), and Android's back goes back through the pages.
  A sign-out, a switch of account or a removal shows the shell again. A server page never goes to the shell's origin
  by itself (its link there goes nowhere), nor does a navigation while a load is under way; only the shell and the
  host go there (the host's own showing of the shell, until its load begins).
- **A server page is its account's.** The account it was opened for is noted when the host opens it, and the page has
  that account (its requests' key, its sockets, outbox and drafts) only while that account is the current one; none
  while a navigation is under way. A switch, sign-in or sign-out closes the server's pages before the current account
  changes. A socket whose account was read before the page's sockets were closed (a load, a switch) is refused as it
  starts, so none outlives its page.
- **Account changes clear the shared origin.** The app waits for the shell to replace the old document before
  clearing app-origin storage. It blocks server pages until cleanup finishes (SEC-CLI-81).
  Current WebViews use AndroidX site-data deletion. Older WebViews use a native-served document to clear Local
  Storage, IndexedDB, Cache Storage and service worker registrations. The app records the storage owner after cleanup
  so it can retry an interrupted switch at startup.
- **The shell's header** is the desktop's, with its counts: Chat, one button for mail and messages, and Notifications
  ([Desktop-Client](Desktop-Client.md#bundled-screens-and-app-windows)).
- **The bundled comms screens** (Chat, Mail, Compose, Calls, My devices) are the shell's, as on the desktop; an encrypted
  room in a server page offers Open in Chat, which shows it in the shell (`open_in_shell`). The app's crypto device is
  made when Chat opens; on a new phone an encrypted room says Set up this device until the key backup is restored with
  the recovery key or the phone is verified from another device ([Chat keys](../interfaces/Chat-Keys.md#a-new-device)).
- **The boundary is the command set.** Tauri counts both schemes' pages as local, so the one capability
  (`capabilities/main.json`) grants the app's commands to both and never to the web. The shell's commands (accounts,
  sign-in, SSO, sign-out, opening a page) check the page themselves (`ShellHost::is_shell_page`): the webview's URL on
  the shell's origin, and the nonce of the shell's current load, which the host hands the shell's document once it has
  loaded (only a document on the shell's origin takes it) and forgets at the next navigation or load, and which each
  shell command carries: the phone's own too (the notification check's `push_check`, `push_check_fix` and `push_test`,
  the room the shell shows, `chat_room_shown`, the calls', contacts' and dialer's; SEC-CLI-97). The room the shell
  showed goes with its page (`MobileHost::page_gone`), as its own word of leaving it comes after the navigation took
  the nonce. A server page has the sockets, the outbox and the drafts of its account, as a desktop app
  window does, the terminal's `/termws` with its binary frames among them (in base64 between the page and the host).
  The device key never reaches a page. The Terminal on a phone has a key bar above the keyboard, fits above the
  keyboard as it opens, and takes a pinch for its font size ([Terminal](Terminal.md#the-desktop-and-mobile-apps-and-phones)).
- **Only the main frame can invoke commands.** A cross-origin iframe of a server page gets neither the invoke key
  nor access to the app's commands. The app patches wry through `[patch.crates-io]` in `crates/moqui-mobile` so
  the changes survive `cargo tauri android init`. The scripts run only on the app's two origins, and the web message
  listener for those origins drops messages from subframes. The bridge defines nothing in a frame either. On the desktop
  CEF already runs Tauri's scripts in the main frame only and tags each IPC message with its frame's URL.
  `scripts/android-frames.py` (run by `scripts/android-smoke.sh`) checks it on the device. `./moq android dev` and
  `build` stop when the app's wry is not the patched copy. A WebView with no web message listeners (an old Android
  System WebView) has no IPC at all: the bridge then shows "This app needs a newer Android System WebView".
- **No window without a gesture.** The patch also turns off `javaScriptCanOpenWindowsAutomatically`, which wry turns
  on, so a page opens no window (and so sends the phone to the web or another app) on its own.
- **A page's dialogs and notifications say whose they are.** A page's `alert` and `confirm` are the app's own native
  dialogs, so each has a title naming who asks: the shell's the app's name, a server page's the host of its account's
  server (every account's pages share the one app origin, so the host tells wry's chrome client as it opens them,
  `RustWebChromeClient.pageServer`), a frame of another origin its own host. `prompt` is refused on the app's two
  origins, so a page of one account's server cannot ask in the app's dialog for another account's password. A page's
  `notify` is titled after its server too (`commands.rs` `notification_title`); only the shell's, which carries its
  nonce, shows as the app's (SEC-CLI-119).
- **A camera capture stays in the app.** A page's file input with `capture` (Chat's camera input) has the camera app
  write the photo or video to `captures/` in the app's cache, a path of the FileProvider's, never to shared storage or
  the camera app's own place; a cancelled capture's file goes at once, the rest when the next webview starts (wry's
  patch, SEC-CLI-89, SEC-CLI-110).
- **A server page's storage scope** (MoquiLib `scopedKey`) and the scopes it is to clear are asked of the host as the
  page starts (`/__moqui-app/page`, the host's own path on the app origin), since one init script serves every page.

## Android's WebView and the schemes

- **No request bodies.** The WebView hands an app scheme a request's headers but not its body, so the bridge sends a
  page's `fetch` with a body (a transition's POST, an upload) to the host as a command (`scheme_fetch`), which answers it
  as the scheme would and follows a redirect in the page. Any other request but a GET or HEAD on the schemes (a form
  posted by navigation) is refused, 405, rather than sent on empty. The headers it hands are User-Agent, Accept,
  Referer, the client hints, `Upgrade-Insecure-Requests` on a navigation and `Origin` on a CORS-mode request; no
  `Sec-Fetch-*`, so a document is told by its Accept, as on the desktop without them. A `scheme_fetch` on the shell's
  origin is answered only with the nonce of the shell's current load (`scheme.rs` `refuse_fetch`), so a server page
  still running as the host shows the shell gets none of the shell's answers (its offline ones, the chat store's
  passphrase); and where any page's comes from is the host's to say: the caller's `Origin`, `Referer`, `Sec-Fetch-*`
  and `Service-Worker` are dropped, and the host sends the page's own `Origin`, `Sec-Fetch-Dest: empty` and
  `Sec-Fetch-Site: same-origin`, which holds as the IPC takes the main frame only (SEC-CLI-06).
- **No redirect status.** A scheme answer cannot be a 3xx, so a document's redirect is answered as a page that goes to
  its `Location`.
- **The shell's files** are embedded in the app (Tauri's assets of `target/mobile-shell`, which `./moq android` stages
  as the desktop bundle's) and served under the same CSP.

## Downloads

The WebView saves nothing by itself, so the host saves what a page downloads in the phone's Downloads (`src/download.rs`,
the Kotlin `Downloads`):

- **A document that is an attachment**, or that the WebView cannot show (a PDF, a CSV, an archive): the page is answered
  204 and stays as it is, its call and its sockets with it (`PageState::stayed`).
- **A link with `download`** to a path on the page's server: the bridge hands it to the host (`download_url`), which asks
  the account's server for it with the account's key, as a fetch of the page's. A link to another site is not taken.
- **An attachment over 64 MiB that a page's own fetch asked for** (a form's export): the page could not be given it whole, so
  the fetch is answered 204 and the host saves the file, as the desktop's does.
- **A file the page made** (a blob or `data:` link, `moqui.saveBlob`): the bridge sends it in parts (`download_blob`).

**Whose download it is** (`src/download_ask.rs`). A tap, or Enter, Space or a pad's press, allows one download with no
question, for ten seconds, so a page may fetch what it saves first. The activity sees the tap
(`MainActivity.dispatchTouchEvent`), not the page, whose script can call the commands itself. Any other download is asked
about in the app's own dialog (`DownloadQuestion`), with the server's name and the file's as it will be saved, the ending
of the server's type with it: one question at a time, the page's others waiting for its answer. A no, or no answer in a
minute, refuses the page's downloads that follow no tap until another page loads. A page of the same server that loads with
no tap since the no, as one that loads itself again does, is not asked about either: its downloads are refused until the
person taps. A no lapses after five minutes, so that a person whose taps do not reach the activity is asked again. A no to a
link of another app (`openExternal`) is for links alone, by the same rules, and one to a download for downloads alone. The question goes with its page and with its activity, as a no (`AppQuestion`, the vault's and the location
share's too). With the app not in front the file is refused, without a question. A tap by an accessibility service
(TalkBack) does not reach the activity, so there the question is asked. The shell's own page needs none for the files it
makes and links.

A tap counts for an attachment that the page goes to only when the request's `Referer` is of the page's origin, or when
the host opened it (a link in the shell): a frame of another origin can take the whole page to a file with a tap in the
frame. So a link with `rel="noreferrer"`, or on a page whose policy is `no-referrer`, is asked about.

**Frames.** An attachment is saved for the page's main frame and for a frame of the same origin that is not sandboxed;
another frame's is refused and logged. The WebView does not say which frame asked, so two things are checked: the
request's `Referer` is of the page's origin (a sandboxed document, a `data:` one and another site's have none of it), and
the page says it has the frame (`frame_script`). While the page has a sandboxed frame or another site's, it vouches only
for a frame whose `src` is the file's address. A blob link in a frame saves nothing.

The body is written as it comes, never held whole. The file is pending in MediaStore, which no other app sees, until it
is whole; one that is refused, cut or finds no space is deleted, and one left by an ended process goes at the next
start. The server's name for a file (else the link's) is made a plain one: no directory, leading dot, control character
or character that reorders the name, a run of white space made one, at most 200 bytes with its extension kept. MediaStore
numbers a name it has already, up to 31; the next file of the name has the time in it (`DownloadRules.keep`). Up to 16 run
at once.

When an account is removed from the app its downloads stop, no file of them is left, and the person is told. Files saved
before stay in the phone's Downloads: they are the person's, and the app does not delete them.

A message on the screen and a notification say that the file is in Downloads, or why it was not saved. The
notification's tap opens the file with an app the person picks, and Share hands it on; nothing opens by itself, and a file the
phone could install or run (`DownloadRules.runnable`) has its tap show the system's Downloads instead. Each file's tap and
Share are intents of its own (`DownloadRules.codes`). Android 8 and 9
have no Downloads an app may write without a permission: there the file is in the app's own Download folder, opened and
shared through the FileProvider.

A download has the proxy's ten minutes. It goes on while the app is in the background as long as Android lets the
process run; there is no resume and no cancel.

## Keys, store, conf and sign-in

- **Device keys** are sealed by an AES-GCM key of the Android Keystore (`KeyVault.kt`, through JNI), which never leaves
  it, and kept in the app's private files (`client/keys/<account>.sealed`). The Keystore is asked twice; a device that
  still cannot make its key keeps them in a plain owner-only file there, and the shell says so (`keyStore: file`). A
  later run with the Keystore seals any such plain key and removes it. The key is not limited to an unlocked device
  (`setUnlockedDeviceRequired`): the outbox and the coming call path (MT2) need the keys with the screen locked. What
  no background work reads, each account's chat store passphrases, is sealed by a second Keystore key that is
  (`client/keys/<account>.chat-store.unlocked`, Android 9 and later; one sealed by the first key before moves as it is
  read), so they do not open while the phone is locked and are never kept in memory.
- **A screen lock.** The shell's account menu warns when the phone has none (`KeyguardManager.isDeviceSecure()`), and
  a shared-device sign-in is refused there: the next person to pick the phone up would open the account in the app.
- **The vault's device memory** is a third Keystore key, used only after the lock screen or a strong biometric. Before
  it keeps the key or opens it, the app asks in its own dialog (`VaultConfirm.kt`, guarded as live location's Send is:
  other apps' overlays hidden, touches through another window refused, the button enabled a second after focus), with
  the app's words: "Remember your vault key on this phone?" with the time, or "Open your vault with the key this phone
  remembers?", naming the account; not again for 30 seconds after Not now. The page sends only the action and the
  minutes, as a server page's script can call the IPC itself
  ([Vaults](../security/Vaults.md#the-desktop-and-mobile-apps)).
- **No backup.** `allowBackup` is off and `data_extraction_rules.xml` excludes every file from cloud backups and device
  transfers: the private files hold each account's store (its mail and chat) and the sealed keys, whose Keystore key
  would not come along anyway.
- **The store** of each account is under the app's data directory (`client/data/`), as on the desktop.
- **`<client-conf>`** is the build's `client-conf.xml`, read at build time; a build for a company's shared phones sets
  `device-mode="shared"`, and one for a company's own server may pin its key
  ([Desktop-Client](Desktop-Client.md#a-pin-of-the-servers-key)).
- **Sign-in** by password as on the desktop. **SSO** opens the system browser (an Android `VIEW` intent) and comes back
  as `org.moqui.mobile:/sso`, an intent filter of the activity, which the server allows by default
  (`webapp-list/webapp[webroot]@app-redirect-uris`).
- **Requests** are moqui-client's, in Rust, with TLS checked by Android's trust manager (rustls-platform-verifier). They
  do not go through Android's network security config (nor would a pin there reach them): plain `http://` is refused but to this device
  (`account::base_url`), so the debug app reaches `http://localhost:8080` through `adb reverse tcp:8080 tcp:8080`. Start the server with the loopback HTTP settings in [Build-Test](../Build-Test.md#android-app). When the verifier cannot start the app makes no request, answers from the store, and the
  commands that need the server say so.

## Reaching the server on the LAN

As on the desktop ([Desktop-Client](Desktop-Client.md#reaching-the-server-on-the-lan)): with the server's name out of
reach and the phone on the server's network (its Wi-Fi, or a routed site network), requests and sockets go to a local
address whose key matches a pin the account learned over the name, tried in the order remembered, entered, announced,
then DNS-SD; the shell says "On the local network", and its account menu's Local network addresses keeps the entered
ones. The connection is moqui-client's own, so Android's network security config is not asked. DNS-SD needs multicast,
which Android filters while no app holds a `WifiManager.MulticastLock`: the app takes one (`LanMulticast.kt`, through
`moqui_client::lan::set_multicast_hold`) for each browse of a second and a half and gives it back after, as holding it
costs battery (`CHANGE_WIFI_MULTICAST_STATE`, granted at install). Not yet tried on a phone.

**Android 17's permission.** Android 17 closes the local network to an app built for it (`targetSdk` 37) until the
person allows it (`ACCESS_LOCAL_NETWORK`, [Android's guide](https://developer.android.com/privacy-and-security/local-network-permission)):
a connection to a local address then runs into its timeout, and DNS-SD finds nothing. The app asks when it first needs
it, never at its start, with its own dialog that says why before Android's (`LocalNetwork.kt`; Rust says when,
`moqui_client::local_network`):

- a sign-in to a server on the local network (a local address or name, or a name that gives a local address), and a Wi-Fi
  mesh radio when it is added: each time, and "Not now" ends it with what to allow in Android's settings;
- an account's server on the local network: once while the app runs;
- the search above, for a server whose name is out of reach: once, without holding up the requests, so a later search has
  the answer. Without the permission nothing is searched.

It is of the Nearby devices group, so Android does not ask again once Bluetooth was allowed for a mesh radio. The
WebView has the app's permission too: without it a call's media does not go directly between two devices on one
network, and takes the server's relay where there is one; a call does not ask for it. Written against Android's guide,
not yet compiled or run on an Android 17 phone.

## The mesh radio

The phone's own mesh radio (plans/archive/Chat-Mesh.md §4.7, CM10) is the desktop's
([Desktop-Client, The mesh radio](Desktop-Client.md#the-mesh-radio)): moqui-client's `mesh` feature, with the account's
`radio` setting, linking by a code sent from the radio, the outbox's mesh path (the app's line with the `clientRef`'s
short form, the peer path of a direct room and its filing, the command MAC and its counter), the store's
`mesh_message` and `mesh_state`, the status and the pages' `outbox.mesh()`, all unchanged. What the phone adds is two
links whose device I/O is Kotlin's (`MeshRadio.kt`) while the codec and the session stay Rust's (`src/radio.rs`,
moqui-mesh's host link), and a way to keep the radio in the background. The account menu's Mesh radio offers USB,
Bluetooth and Wi-Fi.

- **USB.** Android's USB host API with [usb-serial-for-android](https://github.com/mik3y/usb-serial-for-android)
  (3.12.0, MIT, from JitPack, its files checked by SHA-256 in `gen/android/gradle/verification-metadata.xml`, which
  verifies that one dependency and trusts the rest as before): CDC-ACM (nRF52 and ESP32-S3 companions), CP210x, CH340
  and the rest of its prober, at 115200 baud with DTR and RTS set, as a desktop's serial port opens. The dialog lists
  the USB serial devices plugged in (by vendor and product id, the setting's `path`); Save asks Android's question for
  the device's permission. A radio plugged in again is a new device without it: the app asks again, once for that
  plug and only while it is in front; otherwise (in the background, or after a No) the status says "USB permission
  needed" (after a No, unplugging the radio and plugging it in again asks again). Plugging in one of the devices of `res/xml/mesh_usb_devices.xml` (known companions' chips, by vendor and
  product id, never a whole vendor) offers the app, and "always" there gives the permission too. The bytes pass
  through to Rust as they come (`Framing::Stream`), as on the desktop.
- **Bluetooth LE.** The Nordic UART service of a MeshCore companion (`6E400001-B5A3-F393-E0A9-E50E24DCCA9E`; the app
  writes RX, `…0002`, with response, and the radio notifies on TX, `…0003`). Look for radios scans six seconds for the
  service (and lists radios paired already, which do not advertise while another app holds them); the setting's `path`
  is the radio's address. The radio must be bonded (paired in Android) before its link counts: one not bonded is
  paired first, Android asking for the PIN (the one the radio shows, or its default 123456; the device query returns
  it too, and the app never logs it) while the app is in front, and in the background refused with "pair it with its
  PIN"; a bond removed in Android's settings is caught when the notifications are turned on. Opening it connects, asks
  an MTU of 512 (a whole 176-byte frame needs 179), finds the service and turns TX's notifications on; each
  notification is one frame and each write one frame (`Framing::Datagram`). A link whose MTU is under 179 is refused
  with the MTU in the status, and after three such opens the radio is not tried again until it is saved again. A
  radio's private key does not go over Bluetooth ("Keep its key" works over USB only). Over USB the app zeroes its
  own copy of a written frame, but usb-serial-for-android copies a write longer than its first USB packet into a
  buffer of its own, which is not zeroed: a key given to a radio over USB may stay in that buffer until it is reused.
- **To check on a phone:** pairing starts from the address the radio was saved with (`getRemoteDevice`, then
  `createBond`), not over the GATT link; after Bluetooth was turned off and on, a radio not scanned since may be
  unknown to Android, which can then try classic pairing and fail. If it does, pairing moves onto the GATT link.
- **Wi-Fi.** moqui-client's own TCP link, with the desktop's rule: a loopback or private address or a local name,
  checked when saved and at each connect. The emulator reaches a fake radio on the computer through
  `adb reverse tcp:5000 tcp:5000` as `127.0.0.1`.
- **Permissions**, asked only when a radio is added: the USB device's (Android's question at Save), and Bluetooth's at
  the first Look for radios, after the app's dialog that says why (`BLUETOOTH_SCAN` with `neverForLocation` and
  `BLUETOOTH_CONNECT` on Android 12 and later; before it the precise location, which a scan needs there). Refused, the
  dialog says so and nothing is saved.
- **Its position** (plans/archive/Chat-Mesh.md §4.11, CM16). With Send my position as this radio's advert on (off by
  default), the radio advertises the phone's position from the location share's fixes while one is sent: each fix the
  share's service hands Rust (`Native.reportLocation`) also goes to `moqui_client::mesh::device_position`, with or
  without a network, and the radio's thread sets it with a flood advert the first time and after a move of about 110 m
  and five minutes. Off, or with no share running, nothing is sent; while it is off, only a position this app set is
  cleared: the app keeps the position it last set (in the account's store, across a restart), and while the radio's
  advert still carries it the position is cleared and a flood advert says so, tried again each minute; a position
  another app set is left alone, and clearing cannot erase the copies other radios already keep of an earlier advert.
- **In front and in the background.** Without more, the radio is open only while the app is in front: it closes when
  the activity stops (`Native.meshForeground`, `moqui_client::mesh::foreground`) and opens again when it starts, and it
  is not polled; a message whose "waiting" push came while it was closed is fetched at the next push. "Keep the radio
  connected while the app is in the background" (off by default, the setting's `background`) keeps it with
  `MeshRadioService`, a foreground service of type `connectedDevice` with its notification ("Mesh radio connected"),
  started from the app in front while such a radio is open; only then is the radio polled for waiting messages (plan
  §4.7, decided 2026-12-01), every 30 seconds, as Android lets a process in Doze run. With it, Back takes the app to the
  background instead of ending it; removing the app from the recent apps still ends the process and the radio.
- **The JNI surface.** Rust calls `MeshRadio.open(context, conn, kind, address)` (returns once connected, or why not),
  `write(conn, bytes)` (one frame on Bluetooth), `close(conn)`, `devices(context, kind)`, `prepare(context, kind,
  address)` and `keepInBackground(context, on)`; Kotlin calls `Native.meshData(conn, bytes)`,
  `Native.meshClosed(conn, reason)` and `Native.meshForeground(inFront)`. Each open has its own connection number, so a
  late callback of a closed device goes nowhere.
- **Not covered.** Classic Bluetooth serial (MeshCore's companions are LE); a radio's own settings; several radios at
  once (one per account, as on the desktop).

## Offline map packages

The phone keeps downloaded map regions as the desktop does ([Desktop-Client](Desktop-Client.md#offline-map-packages):
the store under `client/data/`, `packages-max-mb`, the checks, the shell's `/__moqui-app/maps/` path and the
commands, and the bundled offline Maps screen: [Maps, Offline packages](../tools/Maps.md#offline-packages)); what differs is who
runs the download (plans/archive/Maps-Offline.md §2.4) and the screen's "Download only on Wi-Fi or other unmetered
networks" choice, the phone's alone.

- **`PackageDownloadWorker`** (WorkManager, `PackageDownloadWorker.kt`, a `ListenableWorker` on a thread of its own, so
  one map download runs at a time and WorkManager's threads stay for `FlushWorker` and `RegisterWorker`; a second
  package's download waits until the first's run ends): `packages_download` hands it the account, package and revision
  (`MobileHost::start_package_download`, `PackageDownloadWorker.start` through JNI), one work per account and package, a
  new revision replacing the work of another, and a tap on Download again replacing a work that has not run (its
  unmetered-only choice with it). It waits for a network, an unmetered one when the shell asks `wifiOnly` (WorkManager's
  `UNMETERED`: a metered Wi-Fi hotspot waits, an unmetered network of another kind does not),
  and storage not low, and calls Rust (`Native.packageDownload`, `native::package_download`) with the process's client,
  made from the store when WorkManager started the process. A cut, a server error or WorkManager's stop (the network or
  Wi-Fi gone, its ten minutes up: `onStopped` pauses the run at its next range, `Native.packagePause`, its own run only:
  the work's id is the run's) keeps the part file, and the next run, backing off from 30 seconds, goes on from its
  length. Its 20th run tells Rust it is the last: a failure then (but a pause, which WorkManager runs again), no
  network, or an exception in the worker (`Native.packageGiveUp`) is made final (`retry` false), so the shell does not
  show a download nothing will run again; the part is kept for the next download asked. A cancel, a delete, and an
  account's data deleted cancel its works (`cancelUniqueWork`, `cancelAllWorkByTag`).
- **The bridge:** `moquiDesktop.packages` on the shell's page only (`list`, `download(packageId, revision, wifiOnly)`,
  `cancel`, `remove`, `status`, `addresses`), with the load's nonce.
- **The offline screen** in the one webview: the drawer's Maps opens Maps' Browse (the server's page, in the webview)
  when the server answers and the shell's offline Maps screen when it does not; a place saved there waits in the
  outbox, and `FlushWorker` sends it when the network is back.
- **Android's WebView and ranges** (a map's here; a page's media comes in parts of at most 4 MiB,
  [Desktop-Client](Desktop-Client.md#media-in-parts)): the patched `RustWebViewClient.kt` hands a 206 body on as it starts at its range,
  and reads an intercepted body's length as an Int32, so no member past 2 GiB less a byte is unpacked (on every device,
  so a package is the same everywhere); the server's `maps@package-max-bytes` (2 GiB) keeps packages under it.

## Speech on this device

Dictation and reading aloud on the phone with no server ([Machine-Learning](../../plans/archive/Machine-Learning.md)
§2.10, M9), as the desktop's client mode has them ([Desktop-Client, Speech on this
computer](Desktop-Client.md#speech-on-this-computer)): the built-in engine (`moqui_client::speech`, on moqui-ml with its
script engine) in the app's own process. **On by default** (D40, the user's of 2026-12-09): the app's `speech`
feature; `./moq android build --no-speech` (or `dev --no-speech`) leaves it out, about 20 MB less in the APK, and the
shell's commands then answer `built: false` and the shell uses the server's speech.

- **Scripts:** the framework's model scripts and their catalog are staged with the shell's files (`ml/`), so they are
  embedded in the app and are its version. The engine reads a script from a file, so at the start they are written to
  `speech/scripts/` in the app's data directory (`src/speech.rs`), again only when the app's differ from what is there
  (a hash of them).
- **Models:** Qwen3-ASR and Qwen3-TTS, run at `q8_0` on the CPU alone (`DeviceSpeech::phone`), kept in
  `speech/models/` in the app's data directory (no backup). A model is downloaded only when the person asks, in the
  account menu's **Speech on this device**, after the dialog with its size, licence and attribution, which on the phone
  also has "Download only on Wi-Fi or other unmetered networks" (checked at first: the models are 1.9 and 2.5 GB). A
  download kept to them waits, as `waiting`, while Android says the network is metered or there is none
  (`ConnectivityManager.isActiveNetworkMetered`, asked every 2 seconds), and one under way pauses there with what
  arrived kept, going on when the network is not metered. **Download now** on a waiting one lets it go on any network.
  Unlike a map package's it is no WorkManager job: it runs in the app's process while Android keeps it. A request
  that fails (the connection a frozen process comes back to is often dead) is asked again from where it stopped, up
  to 4 times, waiting 5, 20, 60 and 120 seconds (a refusal, a 4xx answer, is not); one cut as the network turned
  metered waits as above. A download cut by the process's end resumes when Download is pressed again. Remove deletes
  the model's files.
- **Memory:** one model is loaded at a time (a dictation's model unloads for a reading's), within 60% of the phone's
  memory (admission refuses a model over it), and unloaded 2 minutes after its last use. See [Built-In-Models, On
  Android](../ai/Built-In-Models.md#on-android) for what each takes.
- **While the app is in front:** paused (another app, the screen off), the engine shuts down on a thread of its own:
  a model loading, a dictation and a reading under way are interrupted, every model unloads and the allocator gives
  the freed memory back to Android (`mallopt(M_PURGE_ALL)`, `M_PURGE` before Android 14); calls are refused until
  the app resumes, and the next one loads its model again; downloads go on.
- **Commands and bridge:** `speech_models`, `speech_transcribe` and `speech_speak`, the desktop's names and shapes
  (moqui-client-tauri's `speech`), the shell's alone with its load's nonce; `moquiDesktop.speech` in the bridge, its
  `download(id, wifiOnly)` with the phone's choice.

What it adds to the release APK of one ABI, measured 2026-12-09 (unsigned, `./moq android build --release --target
<abi> --apk`, with `--no-speech` and without):

| ABI | Without speech | With speech | The library, raw | The library, deflated |
| --- | --- | --- | --- | --- |
| arm64-v8a | 50.3 MB | 70.9 MB (+20.6) | 48.1 to 68.7 MB | 21.8 to 27.9 MB (+6.2) |
| x86_64 | 50.7 MB | 72.9 MB (+22.2) | 48.6 to 70.7 MB | 22.0 to 28.7 MB (+6.7) |

The APK stores the library uncompressed, so the installed app grows by the raw figure and a download from Play by
about the deflated one. The models are not in the APK: Qwen3-ASR 0.6B is 1.88 GB and Qwen3-TTS 0.6B 2.50 GB on the
device. In memory they take less than their files, as their linear weights are held at 8 bits and their embedding
tables at bf16: on the emulator about 2.4 GB resident at a dictation's peak and 2.2 GB at a reading's, so both run on a
6 GB phone ([Built-In-Models, On Android](../ai/Built-In-Models.md#on-android)).

## A page that asks for a sign-in

A server page whose session ended, or that has something for a signed-in user alone, calls
`moquiDesktop.requireSignIn({ reason, returnPath })` (`client_require_sign_in`,
`crates/moqui-client-tauri/src/sign_in_ask.rs`; the desktop's app windows have it too,
[Desktop-Client](Desktop-Client.md#a-page-that-asks-for-a-sign-in)). The app shows the shell's sign-in in the page's
place.

- **Whose.** The account the page was opened for, at the server the app has for it: both are filled in, and the
  sign-in says which server asks ("erp.example.com asks you to sign in."), by the address the person once entered. The
  page gives no address, no name and no words: `reason` is `session_expired`, `account_required` or `unauthorized`
  (also for any other), and the sign-in has the words. The page learns nothing of the sign-in or of other accounts.
- **What it answers.** `{ status }`: `signin` (the sign-in shows, and the page goes), `waiting` (it shows already) or
  `later` (nothing was shown). It rejects a `returnPath` that is not a path, query or hash on the page's own origin,
  and a page whose account is not the current one.
- **Afterwards.** Signed in as that account, the person is back at `returnPath`, by default the page as it was.
  Another account's sign-in opens its own shell and forgets the path. Cancel, or Android's back, opens the page again
  with nothing changed, and gives up a single sign-on still open in the browser; an account whose key the server no
  longer takes is signed out, so there is no Cancel for it.
- **The key before.** Signed in again while its key was still good, the account has the new key alone: the app has the
  server end the old one (kept until the server answers, as at a sign-out without a network), and with it what was made
  for that key. Push is registered again by itself. A live location share stops, the contacts sync is turned on again in
  the phone check, and a mesh radio is linked again for its server commands.
- **Not again and again.** One sign-in shows at a time, and for half a minute after it ended (signed in or closed) the
  account's pages are answered `later`. A page then says so itself, with a button that asks once more. A call answered
  or a notification opened while the sign-in shows, or still loads, ends the ask and opens in the shell, in its place;
  an account that is signed out signs in first.
- **What was typed.** The page is loaded again, so it keeps an unsent text itself. What it put in
  `moquiDesktop.drafts` stays in any case. Its browser storage stays while the key was still good, and is cleared when
  the server had ended the key, as at every sign-out.

## The release check

At its start and when it comes back to the front, the app checks the release repository's latest `v*` tag once a day
(`moqui_client_tauri::release::check_if_due`, the desktop's check: [Desktop-Client](Desktop-Client.md#the-release-check),
[Privacy](../Privacy.md)). A release newer than the app is notified once, when the app may notify; the account menu's
Updates (`moquiDesktop.release`, `client_release`) shows the version, the latest release and the last check, with the
daily switch, Check now and Open the release page. A Play install would be updated by Play; the check stays the same.

## Back

Android's back (the gesture or the button) asks the page first (`MainActivity.kt`'s back callback, added after
Tauri's own once the webview is made: `moqui.back.pop()`): an open dialog or menu, then a sheet, a details pane or thread, a room opened from the home's list, and
then the shell's own history all close one at a time. When the page closes nothing (the home with nothing open), the
WebView goes back in its history (a server page), and then back leaves the app as before. The room's back arrow says "Back
to chats" and a pane's "Back to the room". The page has 400 ms to answer, after which Tauri's back goes on. Asking the
page loses Android's predictive back animation (the preview of the screen back leads to).

The host clears the WebView's history when it loads the shell after a sign-in, a sign-out or an account switch, and
when it opens the build's start screen (`start-path`). So Back never shows a page of another account or a blank page,
and at the start screen Back leaves the app.

## Lifecycle

- **Paused** (another app, the screen off): the mirror stops; the store, the sockets and the outbox's sender stay while
  Android keeps the process.
- **Resumed:** the outbox is woken, and the mirror reads ahead again for the shell's account.
- **In the background**, where Android freezes or ends the process, the outbox is sent by a WorkManager job
  (`FlushWorker.kt`): each time the activity stops, and when it finishes (kept by WorkManager before the process
  ends, and run a few seconds later in a process of its own), a job waits for a network and calls Rust (`Native.flush`,
  `native::flush_background`), which takes what is due for a minute (`moqui_client::sync::flush::flush_bounded`) and
  leaves the rest as it was. Past the minute it takes no operation and an upload stops between its chunks (the next run
  goes on from where the server is); each request's timeout is the time left and 30 seconds, so a run ends within about
  a minute and a half. When something is still due, or waits for a later time (a retry's backoff), the job runs again,
  at least a minute later and at most 12 times; a new go-to-background run replaces one not yet run, and has its own
  name, so a long wait of a run again never holds it up. In a process started for it, the client is made from the
  store as for a push; a 401 holds the operation until a sign-in or a renewed key, as in the app. Operations are
  claimed in the store, so the job and the app's own sender do not take one together; one cut off by the process's
  end is sent again at the next start, which the server takes once by its `clientRef` (a mail send on a draft found by
  its id rather than its `clientRef` could, rarely, go twice). A process that is ending makes no client for a run. The
  feeds and the mirror do not run in the background.
- **The activity ends** (backing out of the app): the client stops (`Client::shutdown`) and the app ends the process
  (`exit`), so a process Android would keep cached never has a stopped client; the next start, as after Android kills
  the process, runs the setup again, opens the stores and sends what the outbox kept. Only an activity that finished
  does this (`isFinishing` and not `isChangingConfigurations`, `ActivityEnd` read through JNI): the activity handles
  every configuration change itself (`configChanges`: orientation, size, density, font scale and weight, locale,
  layout direction, colour mode, keyboard, navigation, touchscreen, mcc and mnc), and one made again keeps the client.
- **The renderer gone** (a crash, or Android ending it for memory): the patched WebView client makes the activity again
  with a new WebView, the client kept as for a configuration change, and the shell loads again, from a server's page too
  (`PageState::webview_made`); the page's calls end
  here as at any new document, and the host leaves them for the page that could not (`calls::Legs`: the leg of each
  call, held ones too, as the page's `joined` said it; one `leaveCall` each, by the leg's id), so the others hear it at
  once. The leave has five seconds, and a person who comes back is not put out by it: a leave not sent yet is dropped as
  they join again, the join waits for one on its way (`native::await_leave`), and it names the lost page's connection
  (`generation`, from the socket's `joined`), so the server refuses one that comes after the next page's. A second
  within a minute ends the activity, after the same. Unhandled, the WebView ended the app's whole process. When Android
  ends that process nothing is left to say so, and the others wait for the server's timeout
  ([WebRTC](../interfaces/WebRTC.md)) or the app's next start, whichever is first: the legs not left yet are kept in
  `call-legs.json` of the client's directory (the ids of the call, the leg and the account and the connection's number,
  no key; readable by the app alone), and the next start leaves them in the same way (`calls::Legs::of_last_process`).
- **A page's request with a body** (`scheme_fetch`) is made on Tauri's blocking pool: reqwest's blocking client
  panics on an async runtime's thread, so until MT2 every such POST from the shell answered 500.
- **Notifications:** the page bridge's `notify` shows a native notification (tauri-plugin-notification). Its `tag` (a
  room's `chat-<id>`) is the notification's id, so the same tag replaces it and `notifyClear(tag)` removes it; its
  `link` (any path on the account's server) is kept with it, with the account and the app's signature of both (an
  HMAC with the room links' key), and a tap opens the app at that path only when the signature checks and that account
  is the current one (`commands.rs` `tapped_path`). The activity is exported, and the notification plugin takes any
  app's intent with its extras as a tap, so another app's opens no page, only the app (SEC-CLI-88). The chat's own
  notifications, shown with no WebView, are below ([Chat notifications](#chat-notifications)).

## The incoming call (MT2)

A call rings on a locked phone without the WebView: native code shows it, and the WebView carries the media once it is
answered (plans/archive/Mobile-Desktop.md MD6, MT2; a Rust native audio client is later). The Kotlin is in
`gen/android/app/src/main/java/org/moqui/mobile/`; the Rust is `src/calls.rs` and `src/native.rs`.

- **The ring** comes as the server's FCM data message (`kind` `ring`: `callSessionId`, `caller`, `video`, `expiresAt`,
  `ringSeconds`, `pushId`; [Qvt-Client, Native apps](Qvt-Client.md#install-and-web-push)) to `PushService`, which
  hands it to `CallManager` with no WebView, also when the push started the process. It is the account's whose
  registration `pushId` names (the `subscriptionId` its `registerClientPush` answered, kept in `client/push.json`); a
  ring that is no account's here is dropped. `CallManager` adds a self-managed call to Android Telecom
  (`CallConnectionService`, `android.telecom` directly: no new library or coroutines in the Gradle project Tauri made,
  its callbacks map one to one onto the JNI path, and Jetpack Core-Telecom wraps the same `ConnectionService` below
  Android 14), which gives it the audio focus and a headset's answer and hang-up. When Telecom asks for the ring's UI,
  the `phoneCall` foreground service (`CallService`) shows it: a call notification (CallStyle) with Answer and Decline,
  ringing with the ringtone, and a full-screen intent to `IncomingCallActivity`, the ring on the screen over the lock
  screen. Where Android 14+ does not let the app use full-screen intents (`canUseFullScreenIntent`), or the service
  cannot start, the ring is a notification of its own. It rings for `ringSeconds` from its arrival (the server's time
  left, not the phone's clock), at most five minutes, until the server's `ringEnded` (one that comes first is
  remembered for two minutes, one that says the call is over for half an hour), or the user's Answer or Decline. A push
  that comes more than ten minutes after the ring's end is not rung but shown as a missed call: past it both by the
  phone's clock and by the server's, which the phone knows from the `Date` of the server's last answer to a request of
  the app, in front or not (`Account::clock_offset_ms`). So a phone with a wrong clock rings, as does one that knows no server time yet
  (`CallRules.expiresAt`).
- **Answer** opens the app over the lock screen (`MainActivity` with `setShowWhenLocked` and `setTurnScreenOn`) with
  `org.moqui.mobile:/call?callSessionId=...&nonce=...`. The activity is exported, so any app could send a call link:
  the nonce is one Rust made for this Answer (`Native.callLink`), and Rust takes the link once, within two minutes,
  only for that call (`CallLinks`); any other is refused, and a link the recent apps replay is dropped before tao sees
  it. The host makes the ring's account the current one and shows the shell at its call screen; the screen answers and
  joins through WebrootCall.js only when the host hands it the answer, once (`moquiDesktop.takeAnswer`,
  `call_take_answer`), so a link to a call screen on the web or in a page never answers. A process that was dead
  starts the activity cold: the link waits for the host, the shell starts signed in from the store and then joins.
- **An Answer that has to ask first** (`IncomingCallActivity`, `CallRules.afterAsked`) is one press: when the person has
  answered Android's question for the camera or the microphone, the call is answered by itself. Without the camera a
  video call is answered with sound alone. Without the microphone the page joins, to hear and see the others, and says
  that they do not hear it. What was refused at the Answer is not asked again to join (`MainActivity.requestPermissions`).
  When the ring ended while the question was open, the ring screen stays to say so (ended, or answered or declined on
  another device). When another call rings by then the screen shows that one, and its Answer and Decline are that call's
  (`CallRules.ringShown`). Each time the screen changes from one call to another the two buttons rest for a second,
  disabled (`CallRules.ringPressFrom`), so a press meant for the call before does not answer or decline the next.
- **A network change in a call.** `MainActivity`'s `NetworkWatch` (a `ConnectivityManager` default-network callback,
  `ACCESS_NETWORK_STATE`) tells the call's page when the phone's network changes during a call (Wi-Fi to mobile data
  and back): `moqui.call.networkChanged()` through the WebView, and the page restarts ICE on the same connection, with no
  new join or ring ([WebRTC, On a bad network](../interfaces/WebRTC.md#on-a-bad-network)). On the emulator (Wi-Fi off
  to its mobile data and back, in an encrypted video call) the audio did not drop; not yet checked on a phone.
  On WebView 124, starting the app without a default network can leave calls without ICE candidates after the network returns.
  If a call stays at Reconnecting, restore Wi-Fi or mobile data. Force stop MR Moqui in Android Settings, reopen it, and rejoin.
- **The call in the app.** WebrootCall.js tells the host what the call does (`moquiDesktop.callState`, the shell's
  `call_state` command, then `CallManager.pageCallState` through JNI): `joined` once its media is up (with the page's leg), `left` when it is
  left or could not be joined (an encrypted call this WebView cannot take, offline, not ringing for this account),
  `screen` and `offScreen` as its call screen shows and goes, and `held` when call waiting puts it on hold (the native
  code keeps its call; mapping it to Telecom's hold is the Android part of plans/archive/Comms-Messaging.md phase 4). The Telecom call and the foreground service last while
  the page has the call; one the page has not joined in 30 seconds is given up (while the page's own question for the
  camera or the microphone is open, as on a locked phone until its unlock, in two minutes), and a `ringEnded` (timed out,
  declined, canceled) ends one not yet joined. Over the lock screen the app shows only the call screen of a call
  answered on the ring screen: leaving it (another screen, a server page) shows the lock screen, which asks for the
  unlock, and the app stops showing over it when no such call is left. The ongoing call's Hang up, and a headset's or
  a car's hang-up through Telecom, have the page leave the call. Backing out of the app during a call puts it in the
  background, and the process does not end while a call or a decline is under way.
- **Decline** is the server's `declineCall` transition, posted from Rust with the ring's account's device key through
  the client's proxy (`Native.decline`, a JNI entry point, on a thread of the native code's), with no WebView; only
  that account's server hears of the call, and only its decline counts as told.
- **One client per process.** A push can start the process with no activity: Rust is then given the application
  context by `Native.init` (not tao's `ndk-context`, which tao sets once) and makes the client from the app's data
  directory; the app's setup takes the same one when the activity starts.
- **Push registration.** Firebase's token goes to Rust (`Native.pushToken`), kept in `client/push.json` with each
  account's registration (its `subscriptionId`), and registered with each account's server (`/qapps/registerClientPush`) once per
  token: when it comes, at the app's start for one not yet registered, and at each sign-in (a new key). It is taken
  back (`unregisterClientPush`) before a sign-out or a removal revokes the key. The server keeps one user per token, so
  of two accounts on one server the last registered gets the rings (and the other's registration is forgotten here).
  With the token go the account's own push public key and auth secret (`p256dhKey`, `authSecret`: a P-256 pair and
  secret of each account, `src/push.rs`, kept sealed by the Keystore as the device key is, under
  `<account>.push-keys`), so the server seals what it sends to that account's keys. Two servers can give the same
  `subscriptionId`, so a sealed push is the account's whose keys open it, never the current one by default; an
  unsealed ring (or its end) is taken only when one account can be its and that account registered no push keys, and
  a ring's end ends only that account's call ([Chat notifications](#chat-notifications)). An account whose registration
  another account of its server took (one user per FCM token) is not tried again until something changes. The
  registrations post with no lock held, merged after. One that fails schedules `RegisterWorker` (WorkManager, backing
  off from 30 seconds), which tries until each account's server answers; it is not scheduled at every start, which
  would start the process again after the user backed out. Firebase is asked for a token only once an account is
  signed in; at the last sign-out the token is forgotten here and Firebase deletes it and then its installation
  (`Push.stopFcm`, `FcmPush.stop`), so the phone stays registered with Google for no account, and the next sign-in's
  new token registers (SEC-CLI-121).
- **Permissions:** `POST_NOTIFICATIONS` (Android 13+) and `RECORD_AUDIO` are asked once an account is signed in (at
  the sign-in itself, `CallManager.accountSignedIn`, and at a resume while one is), not at the first start's sign-in
  screen, after a dialog that says why: the microphone so a call can be answered on a locked phone,
  and notifications (messages, mentions and calls) when those are missing too; its Not now leaves out the
  notifications, and asks nothing when the dialog named the microphone alone (SEC-CLI-120). Android's permission
  dialog asks for the unlock first, so on a locked phone the Answer does not ask and the page asks after the unlock.
  `CAMERA` is asked at a video call's Answer or by the page. `READ_CONTACTS` is asked at the first contacts
  search ([The phone's dialer and contacts](#the-phones-dialer-and-contacts)). The location is asked at a chat
  location's first use, or before the first live location share with a dialog that says why ([Live location](#live-location)).
  `MANAGE_OWN_CALLS`,
  `FOREGROUND_SERVICE_PHONE_CALL` and `USE_FULL_SCREEN_INTENT` are granted at install; Android 14+ lets the user (and
  Google Play's policy) turn the full-screen intent off, so after the notifications question the app says why calls
  need it and opens its setting, once. The notification check fixes either later.
- **Firebase is optional at build time.** With `gen/android/app/google-services.json` the build applies the
  google-services plugin and adds firebase-messaging and `src/fcm` (`PushService`, its manifest); without it the app
  builds and runs with push off (`BuildConfig.FCM`, and `Push.kt` asks for `FcmPush` by name), and no Firebase class is
  in it.
- **Versions.** The app's minimum is Android 8.0 (API 26), where self-managed Telecom calls start; the `phoneCall`
  foreground service type is Android 10+ (earlier it has none); the full-screen intent check is Android 14+. Calls need
  WebRTC in Android System WebView; end-to-end encrypted calls need WebView 141 or later (`RTCRtpScriptTransform`):
  below it the ring screen says so, and the page refuses to join such a call (they fail closed). The `moqui-36`
  emulator's WebView is 157, where an encrypted call joins and decrypts.

**A ring without Firebase (debug builds).** `src/debug`'s `DebugRingReceiver` runs the same handler as FCM's; only the
adb shell may send it (it holds `DUMP`). The tempwhitelist stands for the start of a foreground service that a
high-priority FCM message allows; `-f 32` reaches a force-stopped app, which FCM itself does not until the user starts
it again. Its ring is not sealed, so an account that registered push keys (every account signed in since the keys came)
drops it ("A ring of … that is no one account's here"), as it drops its `ringEnded`; a real ring by UnifiedPush (ntfy)
is what rings such an account:

```sh
adb shell cmd deviceidle tempwhitelist -d 60000 org.moqui.mobile
adb shell run-as org.moqui.mobile cat files/../client/push.json   # the account's registration, its pushId
adb shell am broadcast -f 32 -n org.moqui.mobile/.DebugRingReceiver --es kind ring --es callSessionId 100100 \
    --es pushId 100050 --es caller "'Joe Developer'" --es video false --el ringSeconds 40
adb shell am broadcast -n org.moqui.mobile/.DebugRingReceiver --es kind ringEnded --es callSessionId 100100 --es reason answered
adb shell am broadcast -n org.moqui.mobile/.DebugRingReceiver --es kind token --es token debug-token-1
```

The Kotlin rules (`CallRules`: the ring's time, the join watchdog, which `ringEnded` ends a call, which link shows
over the lock screen) have JVM unit tests: `./gradlew :app:testUniversalDebugUnitTest` in `gen/android`, with the
environment of `scripts/android-env.sh`.

A real call to ring: another user starts it on the local server (with `media-server@enabled` true, so it has a media node),
for example `curl -u joe.developer:moqui -H 'X-Requested-With: XMLHttpRequest' -X POST
https://localhost:8443/apps/BasicComms/Calls/startCall -d calleeUserIdList=EX_JOHN_DOE -d video=false`, then the ring
above with its `callSessionId`; with the app in the foreground the `/notws` ring reaches the shell too.

**What needs Firebase and a phone.** A real FCM message reaching the app, asleep or after the system ended its
process; the token's registration from Firebase; a ring on a phone's own lock screen and its full-screen-intent
setting; Bluetooth and speaker routing; two-way audio; and encrypted calls on a WebView 141+.

## During a call (phase 4)

The call's media stays the WebView's; the native code gives it what a phone's own calls have
([plans/archive/Comms-Messaging.md §8.2, §8.3 items 4 to 7](../../plans/archive/Comms-Messaging.md)). The Kotlin is `CallManager`,
`CallConnectionService`, `CallAudio`, `CallService` and `MainActivity`; the rules are `CallRules` (JVM-tested).

- **Every call is in Telecom.** A call rung here is an incoming self-managed call; one the page joins by itself
  (started from a chat, joined, moved to this phone) is placed as an outgoing self-managed call (`placeCall`), so it
  has the audio routes, a headset's hang-up, and the hold of another call. The page says what the call does
  (`call_state`): `joined` (with the call's name: the other people, or the room), `left`, `held`, `screen` and
  `offScreen` (with the call screen's mount token: an older screen's `offScreen` after a newer one's `screen` is
  dropped), and its kind, `video` or `voice` (sent once `joined` is told; one that comes first is kept for it). A car or
  a watch shows the call's name, and a neutral address, not a call id.
- **The page owns its calls.** When the page goes (every new document of the webview, `PageLoadEvent::Started`: a
  server page opened, a reload, the shell's own `location.reload()`, the webview's Back, an account switch, another
  account's ring answered, a renderer gone and loaded again; not a `pushState` or a hash), the calls it joined end
  here, held ones too; a ring, or a call answered on the phone and not joined yet, stays. A `joined` that was on its
  way from the page that went places nothing (the page's end and `call_state` hold one lock, and the native code
  counts the page's loads). Another account's ring answered, or its notification tapped, during a call switches the
  account and so drops the call this page was in without telling its server first; the server sees its leg go with the
  socket. Every way the page loses a call on hold (it ended, moved to another device, or was left) tells the app
  (`left`), and the ongoing notification's Hang up, and its person, are the call the app is in (not the one on hold):
  it ends the native call at once, the page leaving it; one answered on the phone and not joined yet goes with the
  answer the host kept for it.
- **Audio** goes through Telecom (`CallAudio`), each call with its own state, so a second ring does not reset the call
  the app is in, and only that call is routed: `CallEndpoint` on Android 14+, the `CallAudioState` routes before. A
  Bluetooth or wired headset that is there takes the call (also at its start, when Telecom names the earpiece first),
  one that comes takes it at once, and when it goes the call falls back to its kind's route: the earpiece for voice,
  the speaker for video. The call screen's audio button lists the routes (earpiece, speaker, headphones, Bluetooth;
  `call_audio`, `call_audio_route`, each read or asked on the main thread, the command waiting at most two seconds) and
  the user's choice holds for that call, asked again when the call is the app's again after a Swap. The page hears
  each change (`moqui.call.setHostAudio`), and Telecom's mute (a car, a watch) mutes the page (`setHostMute`); its
  first report is the call's state at its start, not a change, so a page that joined muted stays muted. The page's own
  mute is not shown by a car or a watch: a `ConnectionService` cannot set Telecom's mute (no `Connection.setMuted`).
- **The screen off at the ear:** a voice call on the earpiece, with its call screen showing and the app in front,
  holds the proximity wake lock; it follows the app going to the back and coming to the front.
- **Leave the app:** the call keeps going. The `phoneCall` foreground service also takes the `microphone` type once
  the app is in a call, and `camera` for a video call (Android 14 lets a service take them only from the app in front:
  a ring alone keeps `phoneCall`). A video call with the call screen showing (whichever call it shows, a swapped one
  too) goes to picture-in-picture when the user leaves the app (by itself on Android 12+, from `onUserLeaveHint`
  before) or presses Back past the page; the window has Mute and Hang up, the call screen shows only the video
  (`moqui.call.setHostPip`), and the window goes with the last joined call (not when the only call goes on hold). Its
  shape is a fixed 3:4.
- **Hold and call waiting:** the page's hold (Hold and answer, Swap) holds the Telecom call (`held`) and `joined`
  takes it off; Telecom's own hold (another call, a watch, a car) reaches the page (`moqui.call.hostHold`), which holds
  the call unless another is on hold already (the page holds one call at a time), so while one is held the call in use
  has no `CAPABILITY_HOLD` and Telecom does not count on a hold (it has it again after); a hold already on its way
  answers once, and one the server never answers gives up after 15 seconds. A second ring rings through Telecom.
  Answering it on the phone does not make it active while the first is: the page puts the first on hold (Hold and
  answer), and the second is active for Telecom as soon as the first is held, before the page's `joined`.
- **Move to this device** is the page's (`move#Call`): a call moved to the phone is joined there and placed in Telecom
  like any joined one, and one moved away from it is left, which ends its Telecom call.
- **The Telecom library.** These use `android.telecom` directly, and so does the calling account below:
  `androidx.core.telecom` has no managed account, and moving the self-managed calls alone is later work
  ([plans/archive/Comms-Messaging.md §9.1](../../plans/archive/Comms-Messaging.md)).

## Sharing the screen in a call

Android's WebView has no `getDisplayMedia`, so in the app **Share the screen** shares the phone's screen natively, as a
**screen leg**: a second leg of the participant (`CltScreen`, `add#ScreenLeg`) whose only track is the screen, sent by
the app's Rust rather than the WebView ([WebRTC, Presenting in a call](../interfaces/WebRTC.md#presenting-in-a-call);
plans/archive/Comms-Whiteboard.md §3.6, the spike's numbers in plans/archive/MM-Spike.md).

- **Capture.** The system's consent each time (`ScreenConsentActivity`, Android 14 refuses a projection kept from an
  earlier one), then a foreground service of type `mediaProjection` (`ScreenShareService`, before the projection is
  taken) with an ongoing notification whose **Stop sharing** ends the share. The projection draws into a
  VirtualDisplay on a MediaCodec VP8 encoder's input surface: the phone's hardware VP8 encoder where it has one, else
  the platform's `c2.android.vp8.encoder`. The capture keeps the screen's aspect with a long side of at most 1280
  (`ScreenRules`), at most 15 frames a second (`KEY_MAX_FPS_TO_ENCODER`), and repeats its last frame after 250 ms of a
  still screen so a keyframe asked for comes then. A rotation or a resize (`onCapturedContentResize`, the display's
  change before Android 14) starts the encoder again at the new size. The app's own `FLAG_SECURE` screens (an
  encrypted room, a view-once photo; [Screen security](#screen-security)) are black in the capture, Android's rule.
- **Send.** Each encoded frame goes over JNI (`Native.screenFrame`) to the leg's thread in Rust (`src/screen.rs`), a
  str0m client of the media server (the workspace's str0m, on the aws-lc-rs the app already links): one send-only VP8
  video, its candidates from the server's answer (a UDP socket for each local address that reaches one, IPv4 and IPv6,
  and ICE-TCP when the server offers it). The media server's keyframe requests ask the encoder for one
  (`PARAMETER_KEY_REQUEST_SYNC_FRAME`), and the TWCC estimate sets its bitrate (85 % of it, 150 kbps to 2.5 Mbps,
  within what the encoder takes).
- **Signalling through the page.** The page holds the call and its socket, so it signals for the leg: it makes the leg
  for its own leg, gets the app's offer (`screen_offer`), joins the leg on its socket, hands the server's answer and
  offers to the app (`screen_answer`, `screen_remote_offer`), asks for the stage with the leg, and publishes its video
  as the screen. No credential leaves the page, and the server checks the leg is the socket user's. The leg's frames
  never reach the page's own connection. The commands are the shell's (`moquiDesktop.screenStart` and the rest of
  `src/bridge.js`).
- **The end.** Stop (in the call or the notification), a take over or a host's Stop, the page leaving the call, its
  hold, or its socket gone end the share, also one whose system dialog is still up (a consent given after that starts
  nothing, `ScreenRules.Asks`): the page sends the leg's `leave` and stops the app's capture, and the server
  ends a screen leg with its page leg in any case (the WebView is paused while the app is in the background, so the
  page cannot be relied on then). The app's leg ends by itself when its connection is lost for 10 s, and tells the page
  (`moqui.call.nativeScreen`).
- **An encrypted call.** In an end-to-end encrypted call the screen leg is the page device's, with a key index of its
  own (`add#ScreenLeg` with `sframe`), and its frames are SFrame-sealed in Rust exactly as the pages' worker seals
  theirs: the VP8 frame's first 10 bytes (a keyframe) or 3 in the clear as authenticated metadata, then the SFrame
  header, ciphertext and tag (AES_128_GCM_SHA256_128, the `sframe` crate). Its keys are the page's to make
  (`moqui.callKeys.addSender`): each rotation makes one for the screen leg too, sends it to the others' devices over Olm
  as its own, and then hands it to the app (`screen_key`, the first at once, a later one a second on). The leg sends
  nothing before its first key, and the page's own device is never sent a key of its own legs. An app without the
  command (an older build) is refused and the page says so.
- **Not yet.** There is no annotation over another app (Android would need a draw-over permission). A direct call
  moves to the media server before the share starts, as a browser's share does.
- **Tests.** The leg against the repository's media server on loopback, over UDP and ICE-TCP (`screen_tests.rs`, with
  `moqui-rtc` as a dev-dependency); the size and bitrate rules (`ScreenRulesTest`); on the emulator, consent for
  automation is `adb shell appops set org.moqui.mobile PROJECT_MEDIA allow` (and `appops reset` after).

## The phone's dialer and contacts

[plans/archive/Comms-Messaging.md §9](../../plans/archive/Comms-Messaging.md), phase 9. The Kotlin is `DialAccount` and `PhoneBook`;
the Rust is `src/dial.rs` and the commands `call_dial_account`, `call_dial_choice`, `call_dial_from`, `contacts_search`
and `contact_names`.

- **A calling account.** The app registers a managed `tel` `PhoneAccount` (`CAPABILITY_CALL_PROVIDER`, on
  `CallConnectionService`) while an account signed in here has a number to call from: the shell asks its Dialer's data
  as it loads for an account (`Root.qvue` `tellDialAccount`) and tells the host (`call_dial_account`), which keeps the
  accounts that can call (`client/dial.json`) and takes the account away when none can (a sign-out too). Android lists
  it under Calling accounts, where only the user turns it on; the notification check has a row for it, which opens that
  screen. Telecom tells an app whether its own account is on with no permission before Android 12 (`getPhoneAccount`)
  and from Android 15 (`getRegisteredPhoneAccounts`), and on 12 to 14 only with `READ_PHONE_NUMBERS` (declared for
  those versions alone, `maxSdkVersion` 34). The row, read again at each open of the check, says `on`, `disabled`
  (registered, not turned on) or, on 12 to 14 without the permission, `registered` (not known, and on once a number
  came through it). There the row's Calling accounts first asks for the permission, after a dialog that says why (the
  app reads no phone number with it), whose other button opens Calling accounts. An account whose key was revoked elsewhere leaves the
  list at the next start.
- **A number dialed with it** (the phone's dialer, a contact's Call) reaches `CallConnectionService` as an outgoing
  call of that account: `DialAccount.dialed` hands the number to Rust (`Native.dialLink`, a nonce for it, two minutes,
  once), cancels Telecom's own call, and opens the app with `org.moqui.mobile:/dial?nonce=...`; when Android does not
  let the app come to the front by itself a notification hands it over on a tap. The link carries no number, and one the
  app did not make is refused; but any app may place a call with the account (`placeCall`, `ACTION_CALL`) and so
  choose the number, so nothing is called by itself (the decision is for cost and fraud safety). The host shows the
  Dialer with the number filled in, and the user presses Call, once: through `place#PhoneCall`, with the caller ID, the
  fraud limits and the emergency path. The Dialer is the current account's when it can call (or none can: it says
  why), the one account that can otherwise (made current); when several can and the current one cannot, the Dialer
  asks which (`call_dial_choice`, the user's pick `call_dial_from`, for two minutes and for the account it was shown
  on), and the app then switches to none of them on its own. A leading `*67` or `#31#` is Hide my number: the
  Dialer takes it off and sets Hide my number. The call then is the page's, as any call the page joins. Numbers
  Android treats as emergency numbers never come here: Telecom places them on the SIM.
- **Contacts** (`READ_CONTACTS`), read on the phone only, for the shell's page; nothing goes to the server. A phone
  room's numbers are named from them first (`contact_names`, `moqui.chat.nameRooms`), then from the server's
  `call-context` (`find#PhoneNames`); the new-chat pickers find them as the user types (`contacts_search`,
  `moqui.chat.contactOptions`, at least two characters, ten at most). The server is asked for every number of the
  rooms, not only those the phone does not know, so it cannot tell which are in the phone's contacts. The first search
  asks, after a dialog that says why; the names never ask (a room list opened is not a use), and the app does not ask
  again by itself: the notification check's Contacts row asks on a tap, or opens the app's settings once Android no
  longer asks. Contacts allowed later (the question, or Android's settings while the app was away) name the rooms again
  with no reload (`moqui.chat.contactsChanged`, told by `PhoneBook.check`). The phone's contacts name a person's rooms
  only; they group nothing (people across networks, [Comms](../tools/Comms.md#people-across-networks)). In a person's
  room the composer's network button opens their ways as a sheet from the bottom, and the People tab's card fills the
  details pane, its Add a full-screen dialog.

## The contacts sync

[plans/archive/Comms-Messaging2.md §4](../../plans/archive/Comms-Messaging2.md); the server side in
[Sync](../interfaces/Sync.md#the-phones-contacts-sync). Kotlin `ContactsSync`, `ContactsSyncAdapter`,
`ContactsSyncService`, `ContactsAuthenticator`; Rust `src/contacts.rs` (on `moqui_client::carddav`), commands
`contacts_sync_enable`, `contacts_sync_disable`, `contacts_sync_state`, `contact_photos`.
- **On** (the phone check's "Contacts on this phone" row, or the one-time offer after a sign-in to a server with
  `server.features.contacts`; `client/contacts.json` notes the offer until the account signs out): the page runs
  `moqui.reauth.ensure()` (the shell loads `WebrootReAuth.js`), then `contacts_sync_enable`: `unavailable` without the
  server's contact books, before anything is asked; READ_CONTACTS and WRITE_CONTACTS asked by `ContactsSync.ask` after
  its reason dialog (`permissionDenied` makes nothing); `/qapps/contactsAppPassword` with the device key
  (`reauthRequired`: the page runs `moqui.reauth.confirm()` and asks once more); the credentials in the key store as
  `<account>.carddav`, never in AccountManager; an Android account of type `<applicationId>.account` named
  `username@host` (`accountId` in its user data), syncing automatically, periodically (an hour with a push
  registration, else 15 minutes) and at once.
- **Off** (`contacts_sync_disable`): the password revoked, the entry deleted, the account removed with its contacts. A
  sign-out does the last two with no request; the server ends the password with the device key. A revoked password
  makes the next sync's 401, and the row says to turn the sync on again.
- **A sync** (`ContactsSync.perform`): groups (a book each: `SOURCE_ID` href, `SYNC1` ctag, `GROUP_IS_READ_ONLY`) and raw
  contacts (`SOURCE_ID` href, `SYNC1` etag, `SYNC2` book, `SYNC3` photo id, `SYNC4` thumbnail SHA-256, `DIRTY`,
  `DELETED`; rows and photo of the dirty ones) go to Rust (`Native.contactsSync`), which answers a plan applied as the
  sync adapter in batches of 100: clean where `VERSION` is unchanged, groups, deletes, cards, photos last through
  `RawContacts.DisplayPhoto`. Read-only books' raw contacts are `RAW_CONTACT_IS_READ_ONLY`; the server wins a conflict.
  No `CONTACTS_STRUCTURE`: the account is Android's writable fallback type.
- **Many deletions** of one book in a sync (more than 5 and over a fifth of its cards, or more than 50: `plan::too_many`)
  are not sent by themselves, as any app the person let write the contacts can delete them; those sent over the last
  day count with them (`deletesSent`). The rest of the sync goes on, the phone check counts them as not synced, and the
  next time the app is in front it asks (`ContactsSync.askHeld`): Delete on the server (the day's count then begins
  again), or Bring them back. Left
  unanswered it asks again; turning the sync off and on brings them back too. Edits have no such limit: however many
  contacts an app changed on the phone, the changes go to the server.
- **Changes:** a `contactsChanged` push (FCM in `Push.onMessage` before the chat's hand-off, UnifiedPush in
  `Push.onOpened`) asks an expedited sync; the app coming to the front syncs an account last tried over 15 minutes ago.
- **Names and photos:** a ring's sealed `callerNumber` and a chat push's `senderAddress` are looked up with
  `PhoneBook.lookup` (never asking): the Telecom name, the ring notification's Person icon, the ring screen's photo, and
  the chat notification's Person; otherwise the push's name. Chat's room list shows a phone room of one number with
  its contact's photo (`contact_photos`, read beside the names, at most 50 numbers a time, a data URL that never
  leaves the phone).

## Chat notifications

The chat's pushes are shown by Kotlin with no WebView, also when the push started the process
([plans/archive/Comms-Messaging.md §7.4](../../plans/archive/Comms-Messaging.md)). The Kotlin is `Push`, `ChatNotifications`,
`ChatRules`, `ChatActionReceiver`, `PushCheck`, `RegisterWorker` and, for UnifiedPush, `UnifiedPushes`,
`UnifiedPushService` and `RustKeyManager`; the Rust is `src/push.rs` and `src/native.rs`.

- **Sealed pushes, each account its own keys.** A device that registered its push keys gets only `kind`, `pushId` and
  `enc` in each FCM data message: every other field, a ring's too, is sealed to the account's keys (RFC 8291
  aes128gcm). `Push.onMessage` hands `enc` to Rust (`Native.openPush`, on a thread of its own that does no network
  work), which tries each account registered with that `pushId` and takes the one whose keys open it: two servers'
  ids may be the same, and a server cannot make a push that opens as another account's. An opened push keeps its outer
  `kind` (a sealed `notification` has it only outside). A push that is no account's here, or does not open, is dropped
  (logged); only a push with no `enc` at all (a device registered before it had keys) shows a bare "New message". A
  ring that does not open shows a missed-call notification rather than nothing, when its push id names an account here.
  Opening only reads keys: keys a
  server encrypts to are never replaced because the key store failed for a moment.
- **UnifiedPush** (a phone without Google Play; `org.unifiedpush.android:connector`): each account is an instance of
  its own with the distributor (ntfy, for one), whose endpoint Rust registers with that account's server
  (`provider=unifiedpush`) with the account's same keys. The instance is 32 random hex digits kept in `push.json`
  (`Native.instanceOf`, mapped back by `Native.accountOf`) and made again at a sign-in after a sign-out, never the
  account id, which would tell the distributor app the server's host and a hash to test usernames against. An earlier
  build's instances (the account ids) are taken back at the next `registerAll`; the account keeps its endpoint until
  the new instance's comes, which the server's registration then puts in place of the old one. The connector's
  receiver opens a message with its own default key manager, which has none of the account's keys, so the message
  comes still sealed and `UnifiedPushService` opens it in Rust (`Native.openFor`) with the account's keys; one the
  connector says it opened (sealed to its own keys) or that does not open is dropped. A build without Firebase takes
  the phone's default distributor by itself. Where Firebase works it stays: the notification check offers "Use
  UnifiedPush" only after asking, and "Use Firebase" to come back. The instances follow the accounts at each sign-in
  and sign-out (an account signing out has its instance taken back and no keys made again). The server sends no VAPID
  key to the connector (a distributor that requires one refuses: `VAPID_REQUIRED`, logged).
- **Channels:** Messages (and the test notification), Mentions, Texts (an SMS or other bridged room's), Missed calls
  and Other, beside the calls' ringing and ongoing ones; the user sets each one's sound and importance in Android's
  settings.
- **One notification per room of an account** (tag `chat-<account>/<room>`: another server's room of the same id is
  another), a MessagingStyle with the sender and the room, its count when more came, grouped under a summary per
  account, with a conversation shortcut (Android's conversation section). An encrypted room's push has no text ("open
  the app to read it"), and previews off on the server leave it out too. The room the app shows in front (the page
  tells: `chat_room_shown`) shows none. A room's notification is posted at once when nothing was posted in the last
  400 ms, else when that time is up, each room's newest message only, and the account's summary only when its count
  changed (`ChatRules.RoomOrder`, `POST_DELAY_MS`): Android drops a package's posts over about five a second ("Package
  enqueue rate … Shedding"), which ate a burst's last messages. Pushes can come out of order (two of a room sent at once,
  or the push service's own order), and only the seq orders them (a bridged room's sent date is the network's, its seq
  the arrival's): while the room's notification shows, a push of an earlier message changes nothing; for a minute after
  the newest came (`ORDER_WINDOW_MS`) one is dropped even when Android's list, which lags a post, does not show it yet;
  after that, with the notification gone, an earlier message shows. So a server whose seqs started again (its data
  loaded again, a development server) shows nothing new of a room until its notification is dismissed. The newest is
  kept in memory and, in a process started for a push, read once from the notification's extras. A sign-out forgets
  the account's rooms; a read or a sign-out that comes while a room's notification waits or is being posted (in the
  lock the posts hold) leaves nothing of it posted. A read raises the room's floor, how far it was read: the server's
  `clear` up to its `lastReadEventSeq`; the page's read (this phone's or another device's, `notifyClear` with the read's
  `lastReadEventSeq` through `notify_clear` to `clearRoom`) up to that message, or to the newest the app knows of the
  room (its store's, or a push's) when that is earlier; Mark read (once queued) and a reply up to
  their message; a read with no seq (the room shown in the app, a mute) up to the room's newest here. A mark unread (the
  read's `markUnread`) clears nothing. No message at or below the floor shows again (a late push of one read on the
  desktop); the notification goes only when the message it shows (posted here, else its extras) is at or below the
  floor, and a message above it (one that came meanwhile, a partial read elsewhere) still shows. Floors are in memory,
  so below one a server whose seqs started again shows nothing until the app's process starts again. A sign-out is
  counted, and a push is stamped with the count as it is received, before it is opened: one received before a
  sign-out shows nothing of the account after it, and nor does a test, a reminder or a failed reply's notice. At most
  four rooms are posted at once, the rest at the next post. The account's summary is posted again when its count
  changed or it was swiped or tapped away; a read leaves it while another room of the account shows, by Android's list
  or a room posted here in the last two seconds (the list lags a post; a room swiped away long ago does not count).
- **The sender's face.** A message push carries `senderUserId` (a local sender) and, for an outside sender,
  `senderAvatarUrl` (`ChatExternalUser.avatarUrl`, https, at most 512 bytes, left out of a payload over 2800 bytes so
  the sealed push stays under 4096), and neither when it names no sender. The notification's person, and a direct
  room's conversation shortcut, show the sender's initials on a color of the name as the web draws them
  (`moqui.avatar`), always and offline; an outside sender's avatar is fetched in the background (`Avatars`: https on
  port 443 to a public host name, no redirect or cookie, 256 KB, 5 s, kept a day per account, a failure not asked
  again for an hour), and the notification is shown again with it, silently, while it still shows that message. The
  server keeps no image of a local user (a theme's `STRT_AVATAR_URL` is a template the browser fills in), so a local
  sender shows initials. A sign-out removes the account's faces.
- **Actions.** Reply (inline) and Mark read go to the account's outbox in Rust (`chat-send`, `chat-read`) and
  `FlushWorker` sends them, so they wait for the network; a reply that cannot be queued (the account is gone) shows, in a
  notification of its own beside the room's (which keeps its message),
  "not sent" with its text and a tap to the room, and a Mark read that cannot be queued says so in a short notice; both
  go with any read of the room and with a sign-out, and are in no group (a summary's cancel does not take them). After a
  reply the room's notification goes when its message is read, else (a newer message came, or the reply failed) it is
  posted again as it was, quietly: Android spins the reply until the app posts or cancels it. An encrypted room's Reply
  opens the room, since the page encrypts.
  Mute 1 hour mutes the room on this phone. The account, room and message are the action intent's data, which the
  Reply's mutable intent cannot have filled in. A tap opens the room at the message
  (`org.moqui.mobile:/room?account=...&chatRoomId=...&eventSeq=...&sig=...`): the activity is exported, so the link is
  signed by Rust (`Native.roomLink`, an HMAC with the app's own link key) and another app's opens nothing.
- **A room's invite link** (plans/archive/Comms-Messaging.md §18.3 phase 17). A link or QR code opens the room's join page in
  the phone's browser; on Android the page's "Open in the app" is `org.moqui.mobile:/join?host=<host>&token=<token>`
  (a `BROWSABLE` intent filter, `src/join.rs`). A web page makes it, so it is not signed, and it only opens a page: the
  app opens `/join/<token>` in the current account when it is on that host, where the person presses Join. It never
  switches the account (`join_action`, SEC-CLI-99): with another account here on that host the page shown says the
  invite is for it, to switch from the account menu and open the invite again; with none on that host it says so and
  adds none. Android App Links are not used: each server has its own host.
- **Clear and ack.** The server's `clear` (the room was read on another device) removes the room's notification, and
  the summary only when no other room's shows; a read in the app removes it too, Mark all read every room's of the
  account (the page's `notifyClear` reaches
  `ChatNotifications.clearRoom`, as the server sends no clear to the device that read). After a push is shown the app
  tells the server (`/qapps/ackClientPush` with its `ackId`), which the server's push health counts.
- **A sign-out** (each one, one the server did not hear included: no network, a key the server no longer takes) takes
  the account off the phone with no request (`MobileHost::account_signed_out`): its room notifications and their
  summary, its other ones (a test, a reminder: tagged `other-<account>/<tag>`), its rooms' conversation shortcuts
  (`chat-<account>-<room>`, long-lived, so Android keeps them past the dynamic list), a room of it shown
  (`ChatNotifications.forgetAccount`, SEC-CLI-100), its number for the phone's dialer, and its push registration,
  keys and UnifiedPush instance here. The server's take-back of the registration comes before it, when the server can
  be reached. A page's own notifications (`notify`, the notification plugin's) stay until tapped or dismissed.
- **The notification check** (the shell's account menu, "Notifications on this device"; host commands `push_check`,
  `push_check_fix`, `push_test`): the permission, each channel on or off, battery optimization (Android's own; a
  maker's task killer is not detected), the full-screen intent, the push service (Firebase, or the UnifiedPush
  distributor, with a Fix to pick one), whether the account's server has this device's registration, the last push
  received, a stop since, the calling account for the phone's dialer and the contacts; each item that is off has a Fix that opens its system setting (battery optimization
  asks in place; the calling account's Fix asks for the phone numbers permission first on Android 12 to 14). "Send a test notification" asks the server for one (`/qapps/testClientPush`, `send#TestPush`, once a
  device in 10 seconds) and shows the time its own push took to arrive (its ack id among the recent ones).
- **Reminders** (plans/archive/Comms-Messaging.md phase 15). A message reminder comes as a `notification` push (topic
  `ChatReminder`, its own tag `chat-reminder-<id>`): the app shows its title ("Reminder: Ann in Team") and its body (the
  message's start in a plain room, else the server's words) in the Other channel, and a tap opens the room at the
  message through a room link the app signs (`ChatRules.notificationRoom`), never the push's web `link`; a notification
  push that names no room opens the app.
- **Send later.** A long press on Send opens Send later, with a short vibration. In an encrypted room the app holds the
  message and sends it at its time only while its WebView runs; closed, it sends it when it next opens Chat (the
  message is then marked sent late for the sender).
- **Stopped.** A force-stopped app gets no push until it is opened again; the app says once, at the next open, that it
  was stopped (Android 11+, `ApplicationExitInfo` `REASON_USER_REQUESTED`). A swipe from the recent apps is
  `REASON_USER_REQUESTED` too and leaves pushes working: on Android 15+ the notice is only for a start after a force stop
  (`ApplicationStartInfo.wasForceStopped`); before 15 it shows after a swipe as well, so it says "stopped", not
  "force-stopped".

A chat push without Firebase (debug builds), an opened payload as Rust gives it:

```sh
adb shell am broadcast -n org.moqui.mobile/.DebugRingReceiver --es kind debugChat --es payload \
    "'{\"kind\":\"message\",\"account\":\"chat.example.com-0123456789ab\",\"chatRoomId\":\"100\",\"eventSeq\":5,\"roomName\":\"Team\",\"senderName\":\"Ann\",\"snippet\":\"Hi\"}'"
```

## Cards and buttons

A message's suggestion buttons (a card's, or a text's chips, plans/archive/Comms-Messaging.md §18.3 phase 13) are one row under
the bubble that scrolls sideways on a phone, and a card is at most 85 % of the screen's width; a carousel scrolls
sideways with snap on every width. A call button opens the dialer (`tel:`). The rest is Chat's
([Comms](../tools/Comms.md#cards)).

## Add to calendar

A chat event's Add to calendar (plans/archive/Comms-Messaging.md §18.3 phase 19), with no app that keeps calendars, is
`moquiDesktop.calendarInsert({title, start, end, allDay, timeZone, place, description})` (the `calendar_insert` command,
`CalendarIntent.kt`): the phone's calendar app opens on a new event filled in (`ACTION_INSERT`), and the person saves it
there, so the app needs no calendar permission. It answers whether a calendar app took it; when none does (or in an APK
before it), Chat downloads the event's `.ics` file instead.

## A sign-in to a web site

`moquiDesktop.siteSignIn(site)` (`site_sign_in`, `SiteSignIn.kt`) signs the user in to a web site the app knows
(`spotify`), for a server page whose server reads the user's data there. The app's own screen first says which server
gets the session and what it can do with it; after Continue the site's own page opens in a WebView with its own cookies
(a WebView profile, where Android's WebView has them), and the page gets the site's one session cookie, or none when the
user closes the screen. The site's cookies on the phone are removed before each sign-in and after it, and once as the app
starts, from the app's own cookies too where the sign-in has a profile.

## Location and maps

A chat location's Use my current location (plans/archive/Comms-Messaging.md §18.3 phase 20) is the WebView's
`navigator.geolocation`: the manifest has `ACCESS_COARSE_LOCATION` and `ACCESS_FINE_LOCATION`, and the patched wry
`RustWebChromeClient` asks for them at the first use (refused, Chat says how to allow it and offers to enter the place).
Open in maps hands a `geo:` URI to Android (`moquiDesktop.openExternal`, which takes `geo:` beside http, https, mailto,
tel and sip), so the person's maps app opens at the place. The app reads the position in the background only for a live
location share the person started, under its notification (below).

### Live location

A live location share started in Maps, a chat room or a record's page (Share my location with the customer) is sent from
the phone by the app, also while it is in the background (plans/archive/Location-Sharing.md §3.4). Who sees it, its reach,
retention and precision are the guide [Maps, Live location](../tools/Maps.md#live-location); this is the app's part. The
Kotlin is `LocationShare.kt` (the object and `LocationShareService`), `LocationStops.kt` (the stops kept until the
server confirms them) and `LocationRules.kt` (JVM-tested); the Rust is `src/location.rs` with `moqui_client::location`.
`location_allow` and `location_share_start` (as `push_test` and `contacts_search`) run on Tauri's blocking pool
(`moqui_client_tauri::commands::blocking`, a panic answered as an error): the share's read is reqwest's blocking client,
which panics in a debug build and blocks a runtime worker in release when run on one, and the person's answer is waited
for there. The emulator walk `scripts/android-location-share.sh` drives it ([Tests](#tests)).

- **Started by the person's Send in the app's own dialog.** A server page has `moquiDesktop.location` (`allow`, `start`,
  `extended`, `stop`, `status`; the host commands `location_allow`, `location_share_start`,
  `location_share_extended`, `location_share_stop`, `location_share_status`, each for the page's account while it is the current one). Browse's Share asks `allow` first:
  without the location permission the app shows a dialog that says why (to send where you are to the people you chose,
  until the time you chose, with a notification and Stop while it does), then Android's question: for an exact share
  precise and approximate (the person may give either; given approximate only it sends the phone's approximate fixes;
  precise is asked again only after a Not now), for an approximate share approximate alone, so where precise was never
  given the phone's own fixes are approximate (about 3 km² on Android 12+) before the server rounds them. Not now, or
  the dialog dismissed, answers no and no share is started. Once the share is made, `start` names it (its id alone): the
  host reads it from the server with the account's device key (`/qapps/clientLocationShare`, `get#AppShare`: whom with,
  until when, exact or approximate, its interval, its audience version, and that this device sends it), and the app asks
  in its own dialog: "Send your location from this phone to Sam Smith (sam) and Family (4 members) until Fri 09:00? It
  goes on while the app is in the background, with a notification and Stop.", Send or Not now. The words are the
  server's: each person by name and unique username, a group with the members it reaches, "anyone with the guest link",
  and the end with its weekday when it is not today. The dialog refuses touches through another app's window
  (`ObscuredTouches`, and Send's own check of `FLAG_WINDOW_IS_PARTIALLY_OBSCURED`), hides other apps' overlays while it
  shows (Android 12+, `HIDE_OVERLAY_WINDOWS`), keeps Send disabled for a second after it has the window's focus, marks
  its text sensitive for accessibility services (Android 14+), and goes with no answer after a minute. **That native
  dialog is the control**, and it guards two things: the start of sending from this phone, and the audience it sends to.
  A server page's script can reach the app's IPC and ask for a start, but nothing is sent from the phone in the
  background without the person's Send there. The share has an audience version (`LocationShare.audienceVersion`) that
  every change of its audience that can reach someone new raises (an entry added, a group added again, whose snapshot is
  written again; a revoke does not); the phone sends the version the person confirmed with each report, and the server
  refuses a report of another version, or of none from a share sent from a device, with 409 `AUDIENCE_CHANGED` before it
  writes or pushes anything. On that 409 the phone pauses the share, and a notification asks the person to open the app
  (at once when it is in front), where the same dialog asks again with the server's words (Send sends it to that
  version; Not now stops the share on the server; a share not answered, or not read for want of a network, stays paused
  for the next time). So no position the phone sends reaches an audience the person did not confirm, and a person added sees only
  what the server received after the audience reached them ([the reach rule](../tools/Maps.md#who-sees-what)). The end is
  the one the person said Send for. Extended in a page of this app after a tap (`extended`), the share goes on to its
  new end with no question. Extended elsewhere, the person is asked in the same dialog when the phone first hears of it
  (the app in front, else a notice asks to open it), and the share is sent to the end they agreed to meanwhile: Send
  takes the later end, Not now stops the share on the server at the agreed one, and with no answer it is paused there
  and asked about again (`LocationRules.asksAhead`, `asksAtEnd`). The paused shares, the later end and the Not now are
  kept on the phone, so the questions and that stop come also after Android ended the app. An ongoing share, confirmed with no end, goes on. It does
  not guard what the server does with the reports it gets, nor the shares a browser or another device sends. Nor does it
  guard a page in front: with the location permission given, a server page the app shows gets the WebView's geolocation
  with no prompt (`RustWebChromeClient` answers for the app's own origins), as any browser page with the permission
  does, so a page in front can read the position and send it itself while it is open (the `unavailable` path's own
  sending; its reports carry the version the page read). Send starts `LocationShareService`, a foreground service of
  type `location` (`FOREGROUND_SERVICE_LOCATION`), only while the app is in front (`LocationShare.foreground`), with the
  permission and notifications allowed (`LocationRules.mayStart`); `start` answers `started`, `declined` (Not now: a
  share just made is stopped, and the page sends nothing) or `unavailable` (the page sends while it is open, as a
  browser does). Once sharing starts, the app explains optional `ACCESS_BACKGROUND_LOCATION` and the
  battery optimization exemption. A sticky service can restore confirmed shares after process death. After reboot
  or an app update, background permission and notifications allow automatic resumption. Otherwise the app offers
  Resume or Stop on its next open. A deliberate native hold (`consentHeld`) can authorize one matching start within
  a minute, including from the background. It binds the account, share, audience and version, precision, trail and
  duration. A page cannot grant this consent. Stop and sign-out cancel it.
- **The notification** (channel Location sharing, low importance, ongoing) lasts as long as the service sends: "Sharing
  your location with Sam and 2 others until 15:30" (several shares: the first's audience and the latest end), with
  Stop and a tap that opens the app. One the person dismisses (Android 14+ lets them) is posted again by its delete
  intent, and the half-minute check posts it again too; with notifications turned off (Android 13+ lets the person
  during a share) the check stops every share, on its server too, since none is sent without the notification showing.
- **Stop** (the notification's, notifications turned off, or the permission gone) is
  handled before anything else the service does: each share is no longer sent, and its stop on the server
  (`/qapps/stopClientLocation`, so the audience is told at once) is kept in the app's preferences with the share's end,
  tried at once on the location thread and then by `LocationStopWorker` (WorkManager, with a network, backing off from
  30 seconds, also after the process ended) until the server says it stopped it or has no such share, or the share's
  last end known has passed (`LocationRules.stopOutcome`). A stop the person did not ask for now (notifications off,
  the permission gone, the agreed end after a Not now) is posted with `onlySentHere`, and the server leaves a share that another device or a browser sends
  by now; a "Stopping location sharing" notification shows while one waits. An answer
  that is not the transition's JSON (a sign-in page) is a signed-out account, as for a report; a stop let go so before
  the share's end leaves a notice ("your server could not be told; the share shows your last position until 15:30").
  A sign-out posts the account's shares' stops, and those still waiting, while its key is still held
  (`MobileHost::account_signing_out`), when the app can reach the server; and the server stops every active share of a
  device key it revokes (`stop#DeviceShares`), so a sign-out with no network stops them when its pending revoke reaches
  the server (SEC-CLI-108).
- **The fixes.** Android's `LocationManager`, no Google Play services: the platform's `fused` provider (Android 12+),
  else GPS for an exact share and the network's for an approximate one, else whichever is on, never GPS without the
  precise permission (a provider the permission does not reach waits, as with none); on Android 12+ a
  `LocationRequest` of high accuracy while an exact share is sent, else balanced. The interval is the shortest of the
  shares' intervals, at least 10 seconds for moving exact shares and five minutes after two minutes still.
  Approximate shares use their own interval. A configured native filter runs before storage and drops a point
  if the filter fails, produces an invalid position or changes its time. Approximate points are reduced to a cell
  and minute. The encrypted queue keeps only the latest unsent point unless a trail was chosen, then at most
  100,000 points for seven days. Stop, expiry or sign-out clears saved shares and their queues. A renewable share
  keeps retrying Stop even past its old end time. On reconnection, batches of up to 500 go in order to
  `/qapps/reportClientLocations`. Acknowledged points leave the queue. Older servers get one point at a time
  at `/qapps/reportClientLocation`. Both use the
  client's proxy with the account's device key, so the share's device binding (`LocationShare.userLoginKeyId`) takes
  it, within 15 seconds (`moqui_client::location::POST_TIMEOUT`, not the proxy's ten minutes for a page's request: a
  half-open connection gives up and the point waits). A 429 waits `retryAfterSeconds`, a stale point or another 400 is
  passed over, `CLOCK_AHEAD` and `BEFORE_SHARE` send from then on with the server's time, a 408 or a 429 that is not the
  transition's (a proxy, the server's tarpit) waits its `Retry-After` (else the interval, or 30 seconds), no answer
  tries again after the interval; a point that waits is sent when its wait is over. A report on its way as the account's
  key is renewed is taken by the server from the key the renewal replaced, for that key's few minutes' grace
  (`LocationShare.renewedFromKeyId`); an `OTHER_DEVICE` that came while the key changed is tried again once with the new
  key too.
- **It stops** a share at its end, on a 410 or 404, when another device sends it (409 `OTHER_DEVICE`: a Send from here
  in a browser or another phone), at the account's sign-out or removal (`MobileHost::account_signing_out` and
  `account_signed_out`, `LocationShare.forgetAccount`), on Stop (the notification's or the page's), with notifications
  off, and when the location permission is taken away. Android ends the app's process then, so the service cannot say
  so: while a share is kept on the phone, sent or paused, `LocationWatchWorker` (WorkManager, unique, every 15 minutes,
  the least it takes) looks at the permission, and so do each start of the app or its service and a phone restart
  (`LocationShare.checkKept`, `LocationRules.keptCheck`). With the permission gone every share kept is stopped on its
  server while this phone is the one to send it; until then, longer while the phone dozes, its audience sees the last
  position and its age. With the permission there a share not sent waits for the person's Resume. A paused one whose last
  end known has passed may have been extended elsewhere, so the 15-minute look reads it from its server first
  (`LocationShare.readEnded`; the other looks run on the main thread and leave it): ended or another device's it is let
  go, extended it goes on waiting for the person, and with no answer it is read at the next look, until eight days after
  that end, when it is let go (`LocationRules.pausedOver`). The stop of one past that end is tried for a day
  (`LocationRules.stopBy`). The look ends with the last share kept. With no share left the service and its
  notification end. Each share the service no longer sends goes from Rust's reporters too (`Native.forgetLocation`),
  and the page's `status` is the service's own list, so the page never says "sent from this phone" while nothing is.
  Send from this device on a share another device sends takes it over (`sendFromHere`) and starts the service. The app
  bar's chip says "sending from this phone" while the service sends, also after Browse closes.
- **Never logged.** A position goes to no log (Kotlin's `Log`, Rust's), crash report or telemetry: the logs name a share
  and an outcome only.
- **The notification check** lists the location permission (precise, approximate only, or not allowed, with a Fix that
  opens the app's settings) and, while the phone sends any, how many shares it sends.

## Screen security

`moquiDesktop.secureScreen(reason, on)` (the `secure_screen` command, `ScreenSecurity.kt`) turns Android's `FLAG_SECURE`
on for a reason, and off once no reason holds it: no screenshot, no screen recording and a blank recent-apps thumbnail.
Chat's view-once viewer holds `viewOnce` while it is open (plans/archive/Comms-Messaging.md §18.3 phase 16); the reasons are a
set, so a screen-security setting of the app or of a room can hold its own. Phase 21's are `room:<chatRoomId>`, held by
Chat while an encrypted room is shown with Settings, Chat, Privacy on "in encrypted rooms" or the room's own Block
screenshots here, and `app:<account>` (the page's storage scope), from "everywhere in the app": WebrootChat.js applies it
when the shell loads and Chat opens, and the `CHAT_SCREEN_SECURITY` preference applier on each change, on and off at
once. Each account holds its own: any account set to everywhere keeps the flag on, and turning it off in that account
takes away only that account's reason. When another document takes the page's place, what the page held is let go, but
only with the new document's first frame handed to the screen (`ScreenSecurity.pageGone`, then `pageVisible` from
`onPageCommitVisible`), since the page before can be drawn until then; a reason the new document took meanwhile stays,
and where the new document is never shown the block stays. The `app:` reasons are remembered on the phone (`ScreenSecurity.kt`, its
SharedPreferences, one forgotten when it is turned off), so from the next start the flag is on before the first frame,
the splash and the account list included.

### One-time codes

A chat push of a text with a one-time code carries `otp {code}` (plans/archive/Comms-Messaging.md §18.3 phase 21, §7.2 rule
10). `ChatNotifications.showRoom` then adds Copy code: a `COPY` broadcast to `ChatActionReceiver` with the code in the
action's data, which puts it on the clipboard (`ClipDescription.EXTRA_IS_SENSITIVE` on Android 13 and later, a "Code
copied" toast before it). The notification is `VISIBILITY_SECRET`, so a secure lock screen shows nothing of it and Copy
code needs the phone unlocked (a private one with a public version showed the code under Android's default lock screen
setting, SEC-CLI-115). An APK before this change shows the message without the button. It answers whether the flag is on; the
desktop app's (`bridge.rs` `secure_screen`) keeps the window out of screenshots and screen recording on macOS and
Windows, and a Linux desktop has no such member, where the viewer says a screenshot cannot be stopped (SEC-CLI-117). The app's store deletes
disappearing messages at their time as the desktop's does ([Desktop-Client](Desktop-Client.md)).

## Telemetry

The shell's own telemetry is `Measure.kt` (docs/tools/Monitoring.md, Client events). It collects at the level the
current account's server gives, never above it: `Native.telemetrySettings` reads `clientTelemetry.level` of the kept
client config (`/qapps/clientConfig`, from get#BrowserSettings) after the first frame, off the main thread, and again
each time the app comes to the front; the SDK itself starts and stops on the main thread, as its ANR instrumentation needs.
Nothing starts with the level `off` or without an ingest key in the build. Another level, or an account of another
server, stops the SDK and builds it again, at that moment and not before: until the app next comes to the front it
goes on as it was.

- **What it sends.** opentelemetry-android 1.9.0 with its crash, ANR and slow rendering instrumentations only, no
  session id, no screen attributes and no device model. On native views: rage and dead taps. (`Measure` has members for
  attempts and undo too; no native screen calls them yet.)
  Text fields, sliders, lists, the WebView and `FLAG_SECURE` windows are not measured; the WebView's pages measure
  themselves with `WebrootRum.js`.
- **Where.** OTLP/HTTP to the current account's server (`/v1/logs`, `/v1/traces`), or to
  `MOQUI_ANDROID_TELEMETRY_ENDPOINT` (an https receiver such as a local node), with the ingest key of the app's
  source in `MOQUI_ANDROID_TELEMETRY_KEY`. Both are read at build time; without the key nothing is sent. Whoever has the
  APK can read the key: make it one for **Client events only** (Monitor › Sources), which sends nothing else, and take what
  comes with it as any client's word. The requests are the exporter's own (OkHttp), not the native client's: they carry no
  device key, and a build's pin of the server's key does not cover them.
- **Off.** When the app comes to the front and the level is `off`, the exporters stop sending, what the SDK still holds is dropped, and the SDK
  is shut down, which uninstalls its instrumentations.
- **Deletion.** The records carry a random `moqui.deletion.id`, one for each account and server, kept in the app's own
  preferences. When the account's user chose `off` themselves (`clientTelemetry.optedOut`; not when an administrator lowered
  it), the app asks the server that got the records to delete those of the token, each time it comes to the front until the
  server took it, and later records have a new token. Off and on again between two visits to the app deletes nothing of the app's.
- **Tests.** `MeasureRulesTest` (JVM): the levels, when the SDK is built again, the rage and dead tap thresholds, the exclusions, an attempt's
  counts and the deletion request. `native_tests.rs`: the level and the user's own `off` read from the kept client config.

## Web requests and media of a server page

A server page has six more members on `moquiDesktop` (`src/bridge.js`), checked in Rust and not in the page.

- `webRequest({method, url, headers, body})` (the `web_request` command, `src/web.rs`): a request to the web through
  the app, for a page that relays a sandboxed script's requests to an API that sends no CORS headers. It answers
  `{status, headers: [[name, value]], body, bodyBase64, url}`: the body is text when its type is text, JSON or XML
  and it is UTF-8, else `bodyBase64`. The host must be on the list the page's account's server publishes
  (`server.features.webHosts` of `/qapps/clientConfig`, from the conf's `client-pages@web-hosts`). The page names
  none, and an empty list allows nothing. The app keeps the list with the client config it last read for the account
  (`ServerSync::web_hosts`, `moqui_client::sync::feeds::server_of`), so a conf change reaches a phone at its next read.
  `*.example.com` takes the subdomains of example.com, not example.com
  itself. Other limits:
  - https on port 443, with no user or password in the URL;
  - a name that resolves to an address that is not public is refused (loopback, private, link-local, CGNAT, ULA and
    their IPv4-mapped forms; `moqui_lib::http::PublicOnly`), on every redirect too, and no proxy is used;
  - GET, HEAD and POST only; no cookies either way, and no `Accept-Encoding`;
  - each redirect is checked against the list again, at most 5. One to another host drops `Authorization` and the
    page's own headers;
  - 8 MiB each way, 30 s for the whole request, and at most 4 requests at once;
  - the request is the account's (`page_account`): it is refused while a navigation is under way or when the page is
    not the current account's, and its answer is dropped when the account changed while it ran.
- `media.start(info)`, `media.update(info)`, `media.stop()` and `media.on(fn)` (the `media_session` command,
  `src/media.rs`, `MediaPlayback.kt`): what plays, with `{title, artist, artworkUrl, playing, position, duration,
  rate, hasNext, hasPrevious}`. `start` starts a foreground service of type `mediaPlayback`, with a `MediaSession` and
  a media notification (artwork, title, artist, seek bar, play and pause, back and forward 10 s, and Next and Previous
  for a page that plays a list). While it runs the activity does not pause the webview, so the audio and the page's
  timers go on with the app in the background or the screen off. The notification's and the session's buttons come
  back to `on(fn)` as `{action, position}` (`play`, `pause`, `stop`, `seekto`, `seekforward`, `seekbackward`,
  `nexttrack`, `previoustrack`). The service stops at `stop()`, when the page goes, or when the app is swiped away.
  - `artworkUrl` is a path of the account's server (`/apps/mediaFile?...&size=960`), for a private picture: the app asks for
    it with the account's key, up to four times while the server is still drawing it (503), and hands the system a bitmap. No public
    address is needed and no file is written. A picture at any other address is not shown: the phone fetches none for a page.
  - **On the lock screen** what plays is named, with its artwork, unless the phone's owner hides private notification content there (for
    all apps, or for the app's media channel). Then the controls say "Playing" and still work, from when the screen goes off until the phone
    is opened. Android's own media controls show a session as it is, so the session names nothing meanwhile, and a car
    or a headset shows nothing of it either.
- `mediaRelay(url)`: the URL a media element of the page plays, `/__moqui-app/media?url=…` on the page's own origin.
  Some media hosts send an open-ended range (`bytes=N-`) at about the media's own bit rate. The relay asks for at most
  2 MiB of each range, which such a host sends at full speed. The host must be on the account's
  `server.features.mediaHosts` (`client-pages@media-hosts`), with the web request's other checks: public addresses,
  https on 443, each redirect checked, no cookies. The relay is same-origin to the page, so it hands on only media
  (`audio/*`, `video/*`, an HLS or DASH list), and an answer that is not a success comes back as its status with no
  body. It relays at most 4 ranges at once, and one more waits up to 5 s.
- `openExternal(url)` also opens another app's own scheme (letters, digits, `+` and `-`, as `notes-app:`), never the
  phone's files, scripts or intents: after a tap of the person's in the page (within ten seconds, one link a tap, a tap
  that allowed a download not again), else, as with a screen reader, when they say yes in the app's own dialog, which
  shows the server and the link and goes by the rules of a [download's](#downloads), with a no of its own. Its promise rejects when the link is
  not opened, and when no app on the phone opens it, so the page can offer another way.
- `share({title, text, url})` opens Android's share sheet with the text and the URL (the URL once, when the text does
  not have it already), without the app itself in the list; its promise rejects when all three are empty.
- `openLinkSettings()` opens the app's "Open by default" settings (Android 12 and later; the app's details before),
  where the user lets the app open the links of `MOQUI_ANDROID_LINK_HOSTS` ([Links to the
  app](../../crates/moqui-mobile/README.md#links-to-the-app)).

A page's fullscreen (a video's fullscreen button, or `requestFullscreen`) shows over the activity in landscape with the
system bars hidden, and Back leaves it first (the patched wry `RustWebChromeClient.kt`).

## Share and autofill

[Autofill-Tools §3.12](../../plans/archive/Autofill-Tools.md#312-android) (AT7).

- **Share target.** Every build takes `SEND` of text, images and any file, and `SEND_MULTIPLE` of images and files
  (`MainActivity.shared`). Files are copied to the app's cache (`cache/share`) on a thread of their own by
  `SharedFiles`. `ShareRules` allows only another app's `content:` address: no `file:`, no provider of the app's own,
  none the app reads by its own permissions. It takes at most 10 files, each at most 20 MB (the server's limit), and
  60 MB in all. `src/share.rs` keeps the share and tells the shell's Share to its text and its files' names, types and
  sizes, never their paths. Text goes to today's note in Knowledge, a task, a chat room or a mail. Files go to Files
  when their type is one it keeps (`share.rs` `FILE_TYPES`: images, PDF, text, office documents; Share to marks the
  others and sends none of them), and images that fit (PNG, JPEG, WebP or GIF, each at most 2 MB, 7 MB in all) can go
  to today's note as its files. The app sends them itself with the account's key (`share_send`,
  `moquiDesktop.shareSend`), never through the page. Files go as a multipart upload to `/rest/s1/moqui/files/capture`
  (`capture#File` with `fileName`, kept in the user's Files under Shared). A note's images go to
  `/rest/s1/moqui/wiki/capture` (`capture#WikiPage` `images`). A copy is deleted once sent, on Cancel, when another
  share replaces the dialog, or after 30 minutes. A file that failed stays for that time, offered again by Retry
  (or Discard) on the failure's notice. The server refuses Files and today's note to an account from outside the
  organization (a customer, a visitor, a project's client), and the notice says so.
- **Autofill service** (Android 11 and later). `MoquiAutofillService` answers one entry, a dataset whose
  authentication is `AutofillActivity`. That activity opens the vault from device memory (the key's prompt over it),
  lists what `src/autofill.rs` allows and answers the picked sign-in as the dataset that fills. The answer also
  names the password field to save (`SaveInfo`). The OS's save request reads the username and the password (a new
  password before the current one) from the request's screens. It holds them in the process by a token
  (`AutofillSave`, cleared by a timer after 10 minutes), and opens `AutofillActivity`'s save mode, which keeps it
  while it is made anew (a rotation, a theme or font change). There the person names the sign-in (by default the
  site Rust's rules give, else the app's label) and, after the unlock, updates a matching item's password or saves a
  new sign-in in an open vault (`Native.autofillSave`: `host_set_password`, `host_new_login`). A browser's sign-in
  is saved for its site (a known browser only), an app's for `androidapp://<package>#sha256=<fingerprint>` of its
  current signer (`AutofillFields.certificates` puts it first). A form that is a web page in an app that is not a known
  browser is neither: the app is not added to a sign-in and the sign-in is not saved, since the app may show any
  site (`Request::not_the_apps`), and both screens say so, before a pick: the picker to check the page's address, or to
  use the vault when it has nothing to offer, the save screen to use the vault; the save screen then
  offers no new sign-in. The picker names the site or the app, and marks a sign-in kept for an http address "not secure
  (http)" on a page over http; where the browser does not say how the page came, the picker says that instead. The
  password goes to Rust once, as its own UTF-8
  bytes, and is cleared in Kotlin and in Rust.
- **The vault in the autofill's and the provider's processes.** A process the OS started for them alone gets the
  device memory keys and the vault's sweep, as the app's start sets them. Each of the app's processes locks every
  vault session when the screen goes off or comes on (`Native.ensure`'s receiver; Android 14 and later deliver the two
  as one most-recent group, held back while the process is cached, so a cached process may get only the screen-on).
  Before answering, `Native.guardVault` locks them when the screen is off, the device is locked, or the device slept
  since the screen last came on, the person passed the lock screen, or a vault key opened (`Native.noteAwake`). Rust
  also locks them when the sweep's wait ran past 75 seconds on the monotonic clock (`lock_if_sweep_late`: a frozen
  process, once per freeze; a sleep does not count). After such a freeze the next fill asks for the biometric again. A
  sleep found by the sweep's clocks locks every session, a key opened in the seconds after the wake included (it asks
  again once). A query reads the open vaults again when the host's list is over 30 seconds old (`host_refresh`). The
  read runs on its own thread, waited for at most 2 seconds. It is passive (it does not put off the idle lock), never
  reopens a session a lock closed, and never stores over a newer load.
- **Credential Manager provider** (Android 14 and later; [Autofill-Tools
  §3.13](../../plans/archive/Autofill-Tools.md#313-passkeys), `androidx.credentials:credentials` 1.6.0, Apache-2.0).
  `MoquiCredentialProviderService` answers the OS's sign-in sheet and save sheet. It is declared with
  `BIND_CREDENTIAL_PROVIDER_SERVICE` and `res/xml/credential_provider.xml` (passwords and passkeys), and is on only
  from API 34 (`values-v34/bools.xml`). The sign-in sheet gets the autofill's password matches for the app or the
  browser's site, and the passkeys of the request's relying party (`host_passkeys`). While the vault is locked it gets
  one Unlock action. The save sheet gets a passkey or password entry for each open vault, or one entry that unlocks and
  then asks which vault. A site with one of its exclude list already in the vault gets an entry that answers
  InvalidStateError. Each entry has its own pending intent (`Intent.setIdentifier` of the whole entry) and opens
  `CredentialActivity`, which is not exported and has no WebView. It opens the vault from device memory when it is
  locked, as `AutofillActivity` does, and answers with a `PasswordCredential`, a `PublicKeyCredential` (the WebAuthn
  JSON the desktop's tabs make: base64url fields, the `none` attestation), a new passkey, or a password saved by the
  autofill's save. Its operation runs once, kept by a token over a remake of the activity (`CredentialFlight`).
  `src/passkey.rs` decides what is answered to whom ([Vaults](../security/Vaults.md#passkeys)):
  - A browser's origin is taken only from a known browser.
  - An app's origin is its `android:apk-key-hash`.
  - An app gets a passkey only for a site that an item of the passkey's own vault names it for. The app is first
    added to the site's sign-in in that vault through the autofill's "Add this app". The provider makes no Digital
    Asset Links fetch.
  - A passkey says its user was verified only after a verification at that use: the vault opened from device memory
    in the activity, or else a biometric or the lock screen asked before the passkey is used or made
    (`KeyVault.verify`). A site whose `userVerification` is `discouraged` gets no prompt and no UV flag.

  To turn it on: Settings › Passwords, passkeys & accounts (on some phones Passwords & autofill) › Additional
  providers › MR Moqui vault. To make it the preferred service, use Preferred service › MR Moqui vault, which also
  makes it the autofill service. Chrome uses another provider for passkeys and passwords only with Chrome's Settings ›
  Autofill services › "Autofill using another service" (Chrome 131 and later). Chrome restarts after this is set.

## Known gaps (MT1)

What fills each gap of MT1 and MT2 is MT3's record ([Mobile-Desktop](../../plans/archive/Mobile-Desktop.md#android-track-md6)).

- The counts and presence (`setCounts`, `setPresence`) do nothing.
- UnifiedPush is not checked with a distributor: the emulator has none, and its opening (the account's keys) is the
  Rust tests'. A real distributor (ntfy) delivering to a phone is not tried yet. A local sender's notification shows initials
  only: the server keeps no user image (above, The sender's face).
- An event stream is answered 503.
- A download has no resume and no cancel, and nothing keeps the process for it in the background ([Downloads](#downloads)).
  Its Android 8 and 9 path (the app's own folder) has not been run on one.
- A form posted by navigation is refused with 405 (above), not sent without its body; the bridge's `fetch` covers the
  webroot's requests.
- SSO is checked to the hand-back's intent and its refusal of an unknown sign-in; a sign-in through a provider waits
  for a server with one.

## The default phone app (phone APK)

`crates/tauri-plugin-sim-dialer` ([Comms-Messaging2 §3](../../plans/archive/Comms-Messaging2.md)): `SimInCallService` (managed
calls only, Telecom rings) and `SimCallActivity` (native, over the lock screen, a CallStyle ring; a dual-SIM call set to
ask every time offers the SIMs, `phoneAccountSelected`; after Merge it shows Telecom's conference, the parent call with
its parts listed, and End, hold and mute act on it, Merge and Swap shown by its own capabilities; a caller is named
by the phone's contacts, else by the number with the name the network gives beside it, marked as the network's);
`SimCalls.place` checks `isEmergencyNumber` first and places an
emergency number with no account handle. Every number the Dialer hands over reaches it, whatever line was picked (one
that does not parse is no SIM), and the keypad asks on the main thread, never behind the library. When Android refuses
the emergency call (the role not held, so no `CALL_PHONE`), the phone's own dialer opens with the number (`ACTION_DIAL`
to the default dialer when another app holds the role, else the system's dialer, never the app; Telecom's
`createLaunchEmergencyDialerIntent` is a system API) and the page says so (`sim_dial` answers `dialer`). For 30 minutes after an emergency call every incoming call rings (no Blocked prefix
or Silence unknown callers holds it) and a ring is answer-only, as in emergency callback mode; overlay taps are not
dropped on an emergency call's screen (the overlay defence is below Android 12 only). `SimScreeningService` reads the
Blocked list's copy (`/qapps/phoneScreening`, refreshed at start, at the front and every 6 hours as the unique job
`moqui-screening`); `SimDialActivity` hands DIAL to the shell's Dialer through `/dial?nonce=` with an account, else
shows its own keypad; the role after the app's dialog. The Dialer's lines and Recents are `sim_lines` and
`sim_call_log`; the shell's call bar hears `simCall` (`moqui-sim-told`). A long 1 on either keypad with nothing typed
calls the SIM's voicemail (the shell's Dialer through `sim_dial` with `{voicemail: true, line}`, on the SIM line picked
or the default voice SIM; `SimCalls.voicemail`, which places it through `place`); after digits it is a press of 1, and
`sim_dial` with a number always goes to `place`, so 9, 1, then a held 1 is 911.

## The phone APK

A second build, a direct download: `./moq android build --phone` (cargo feature `phone` = `sim-sms` + `sim-dialer`,
crates `tauri-plugin-sim-sms` and `tauri-plugin-sim-dialer`, members of moqui-mobile's workspace), as `org.moqui.phone`
"MR Moqui Phone", beside the default APK, whose id (`MOQUI_ANDROID_DEFAULT_APP_ID`) its `<queries>` names. Only this
build merges the plugins' Android libraries, so the default APK has no SMS, call log, call or phone-state permission
(`android_settings`). The shell's `sim_*` commands are in every build and answer `{unavailable: true}` without their
part; the plugins reach the app through `SimHost` (`src/sim.rs`, installed by `Native.init(context, dataDir)`), their
pushes (`sim*` kinds, `simSend`) through `Native.pluginPush`, and a compose from Android through
`org.moqui.mobile:/sim?nonce=` to Chat (`simTo`, `simText`, and `simFiles` for pictures and videos shared into it).
The phone check shows "Default texting app", "Texts on the server" (Turn on, in the account the user picks when several
are signed in, asking once for the number of a SIM that does not say it; Turn off; Import again), "Picture messages on
mobile data" (downloaded by themselves, or waiting for Download) and "Default phone app"; when the default APK is also
installed, a row (and a notice at the first start) says to remove it, so notifications do not come twice. The last
sign-out while MR Moqui is still the texting or phone app says so, with Change (Android's default apps settings). As
the default texting app (`sim-sms`), the app lists the phone's SIM threads from Android's message store; a text
arrives with a notification (Reply, Mark read; a one-time code hidden on the lock screen, with Copy code), and a text
from a number on a Blocked list is kept but not notified, its thread under Spam and blocked; a picture message from one
is not fetched by itself and waits for Download. A block or unblock made
on the phone fetches the Blocked list's copy again at once (`sim_state` `refreshScreening`). Taking the role first
warns that RCS chats on this SIM fall back to SMS and MMS. With Texts on the server on, each thread syncs as a room, and
a text written on the desktop goes out through the phone (a `simSend` push, or the 15-minute job). A read on the
desktop or the web marks the SIM thread read on the phone up to the newest text read there, and clears its notification
when nothing newer is unread: the server's clear of a SIM room names the room's key (`simRoom`) and that text's date
(`simReadDate`), which `src/push.rs` hands the plugin as a `simClear`. Chat reads the SIM threads
through `moquiDesktop.sim` (threads, thread, send with pictures and videos, read, remove) and hears
`moqui.sim.told('threads' | 'thread' | 'simChanged')`; a compose opens `Chat?simTo=&simText=`. A person's card on the
phone offers "Text from this phone's SIM" for a number with no synced SIM room.
Designs: [Comms-Messaging2 §2 and §3](../../plans/archive/Comms-Messaging2.md).

## Tests

- `cd crates/moqui-mobile && cargo test`: the page check, where a navigation goes, the
  sealed key store, the schemes' redirect and `fetch` handling, the build's conf, the bridge's split by origin, live
  location's ask from the page and its reports through a stand-in poster (`location_tests.rs`), and the web request's
  and the media relay's checks (`web_tests.rs`, `media_tests.rs`, with no network).
- `cd crates/moqui-client-tauri && cargo test`: the schemes' answer, with no network, and a page's ask for a sign-in
  (`sign_in_ask_tests.rs`: whose it is, one at a time, the pause, the way back).
- `node --test crates/moqui-mobile/test/bridge-signin.test.mjs`: both apps' `requireSignIn` and the sign-in it shows
  (`./moq verify-js` runs it too).
- `cd crates/moqui-mobile && cargo test --workspace --features moqui-mobile/phone,moqui-mobile/speech`: the phone
  APK's host (`sim.rs`, `screening.rs`) and the plugin crates, and speech on the device (`speech_tests.rs`: the model
  scripts staged from the app's files once and again when they change, a fake script's dictation from them only while
  the app is in front). The unmetered wait (and the network turning metered mid-download, a request cut with it, the
  retries and Download now) and the background's unload (a load under way interrupted) are `moqui-client`'s
  (`speech::tests`).
- `scripts/check-android.sh`: clippy for both Android targets, then the plugins' Kotlin: the phone APK's Gradle sync
  (a cargo check of the app with `--features phone` and `TAURI_ANDROID_PROJECT_PATH`, as `./moq android build --phone`
  makes it, which puts the plugins' libraries in `gen/android`'s settings) and `./gradlew
  :tauri-plugin-sim-dialer:testDebugUnitTest :tauri-plugin-sim-sms:compileDebugKotlin` there: the plugins' Kotlin
  compiled against the public SDK (cargo builds only their Rust; a system API once broke the phone APK's build) and
  `SimCallRulesTest`. That part is skipped without a JDK or an Android SDK, or with `ANDROID_CHECK_GRADLE=0`. The
  script puts the two Gradle files back as they were when it ends, and a default `./moq android build` writes them
  again (its build script marked changed) when they still name a SIM plugin, so the default APK never merges the
  plugins.
- `./gradlew :app:testUniversalDebugUnitTest` in `gen/android` (`ANDROID_HOME` set): the Kotlin rules' JVM tests
  (`PackageDownloadRules`: the map download's constraints and its resume; `DownloadRules`: a saved file's type, number and
  what is not opened; `CallRules`: the ring's time, an Answer that asked for the camera first, the audio route,
  the screen at the ear, picture-in-picture, the service's types, the calling account's state, a contact's number, the
  contacts' question once; `ChatRules`: channels, tags, links, mute; `LocationRules`: live location's interval moving,
  still and approximate, its stop rules, its start only from the app in front, the provider and the notification's
  words; `MeshRules`: a Bluetooth notification one whole frame up to 176 bytes, a write within the MTU, USB bytes
  passed through in order, Bluetooth's permissions on each Android, the one write in flight and its late answer
  ignored, a radio taken only bonded and paired only in front, a USB permission asked once per plug and only in front,
  a too-small MTU given up after three opens until saved again; `ShareRules`: a shared address refused unless another
  app's `content:`, a share's caps; `AutofillRules`: a field's kind, a save request's username and password;
  `CredentialRules`: an entry's request code and identifier, its title, a refusal's WebAuthn error, when the person
  is verified).
- The share target and the autofill's native half: `src/share_tests.rs` (a share's files taken only from the share
  folder within the caps, their copies deleted when sent, dropped or stale, a note's images, the multipart body),
  `src/autofill_tests.rs` (a save's password taken out of its JSON, the site or app a saved sign-in is for),
  and the Credential Manager provider's `src/passkey_tests.rs` (a known browser's origin taken and an unknown one's
  refused, an app's origin made from its signer and its own client data hash ignored, a relying party the origin may
  not use refused, an app's passkey only for a site an item names it for, the WebAuthn request and response JSON).
- The mesh radio's links: `cargo test -p moqui-mesh` (`link::host`'s reader and writer; `tests/host_link.rs`, the
  connection over a fake Bluetooth link and a fake USB link in front of a fake radio, a 160-byte message each way and a
  device lost and opened again; a 176-byte frame whole on a Bluetooth session), `cargo test -p moqui-client --lib
  mesh::host_tests` (a phone's radio on the app's own link: the kinds, the platform's refusal, the radio closed in the
  background unless kept there and the service told) and `src/radio_tests.rs` here (a connection's data and loss
  routed by its number).
- `cargo test -p moqui-client --lib location`: `report_location`'s reporter (the newest point only, 429, a stale point,
  the device's clock, a 410, 404, another device or a sign-out stopping it).
- Instrumented, on the emulator when asked: `CallTelecomTest` (a joined call in Telecom, held and resumed by the page,
  its audio on the earpiece for voice and the speaker for video, the page's choice holding, left); `DialAccountTest`
  (the calling account registered and taken away, a dialed number handed to the app by a nonce only with Telecom's call
  cancelled, a number the app does not call refused, a contact named and found); `ChatNotificationsTest`
  shows an opened push and checks its channel and
  actions, another account's room as another notification, a mention's channel, an encrypted room's lack of text, Reply
  and Mark read through a stand-in outbox (ids from the intent's data, not its extras), a
  reply that could not be queued, `clear`, Mute, the room in view, a room's older push leaving the newer message, a burst (shuffled in one room, in order over two) ending on each room's newest, a clear forgetting the newest, a push or ring that does not open, and an account's
  sign-out taking its notifications and shortcuts off and leaving another's. Build the
  test APK without the Rust tasks (the app's `.so` from
  `./moq android build --target x86_64 --apk` stays), install both, run it:

  ```sh
  ./gradlew :app:assembleUniversalDebug :app:assembleUniversalDebugAndroidTest -x rustBuildArm64Debug \
      -x rustBuildX86_64Debug -x rustBuildArmDebug -x rustBuildX86Debug -x rustBuildUniversalDebug
  adb install -r -g app/build/outputs/apk/universal/debug/app-universal-debug.apk
  adb install -r -g app/build/outputs/apk/androidTest/universal/debug/app-universal-debug-androidTest.apk
  adb shell am instrument -w org.moqui.mobile.test/androidx.test.runner.AndroidJUnitRunner   # all; -e class one
  ```
- `PageStorageTest`, on a disposable installation (it clears the app origin's storage): a fixture page on the app
  origin puts a localStorage key, an IndexedDB database, a Cache Storage cache and a service worker there, and after
  `PageStorage.clear` a second page finds none of the four. On a WebView without AndroidX site-data deletion this is
  the native-served reset document's path.
- `MediaPlaybackTest` (instrumented, as above, on an emulator with no PIN, as it sets one for its time): a private picture in the media
  notification, and on a lock screen that hides private content neither it nor the names, in the notification or the media
  session, until the phone is opened.
- `scripts/android-smoke.sh`: on the emulator when asked (not in `./moq test-all`): install, start, the shell's ready
  line in logcat, a screenshot, a notification tap another app makes up (`am start` with the plugin's extras) refused
  with no page opened, the frame check, then back out and start again. With a release APK
  (`MOQUI_MOBILE_APK`), which has no DevTools socket, it skips the frame check and checks instead that R8 kept the
  classes Rust calls by name (`dexdump`) and that the log has no JNI lookup failure. With `MOQUI_SMOKE_APP=/qapps/...` and an
  account signed in, the frame check opens that server page and puts the frames there, and checks that the page cannot
  call a shell command or go to the shell's origin itself.
- `scripts/android-maps-offline.sh`: the acceptance walk `MapsOfflinePackage` of offline map packages, on the emulator
  when asked (not in `./moq test-all` or `accept-all`; about half a minute once the server's data is saved). It starts
  the server half, the tools acceptance spec `MapsOfflinePackage` (a small archive registered as a basemap, a saved
  place, a postal code, Overture rows and the user's package of the region, built), with `moqui test --serve` on
  `127.0.0.1:18086`, which the app reaches through `adb reverse`; installs the debug APK with its data cleared; and
  drives the app over its WebView's DevTools socket (`scripts/android-maps-offline.py`): sign in, Offline maps,
  Download until installed; the network cut (airplane mode, Wi-Fi and data off, the `adb reverse` removed) and the app
  ended in the background and started again (a connection made through `adb reverse` outlives the rule's removal);
  the drawer's Maps opening the offline screen; the package opened, its tiles drawn (the packaged style's earth and
  water colours in the map's canvas), offline and its built date said; a saved place, a postal code, an Overture place
  and an address found; a place saved, waiting in the outbox and not on the server; the network back, the outbox
  sending it and the server listing it. Needs the debug APK, a `./moq build --debug` binary (or
  `MOQUI_WALK_PACKAGE=release`) and python3's websocket-client; the server's log is `target/maps-offline/server.log`.
- `scripts/android-location-share.sh`: the phone half of the acceptance walk `LocationShareWalk` of live location
  (plans/archive/Location-Sharing.md LL7), on the emulator when asked (not in `./moq test-all` or `accept-all`; about 40 s once
  the server's data is saved). It serves the tools acceptance spec `LocationShareWalkFixtures` (loc.walk.ann, ben and cy
  in Walk family) with `moqui test --serve` on `127.0.0.1:18087`, reached through `adb reverse`; installs the debug APK
  with its permissions granted and its data cleared; and drives the app over its WebView's DevTools socket and Android's
  own UI (uiautomator, `scripts/android-location-share.py`): sign in as Ann, the drawer's Maps, Share my location with
  Walk family (the emulator's position by `adb emu geo fix`), the app's confirmation dialog read and answered Send once
  Send is enabled, Browse saying the phone sends it, the foreground notification naming Walk family, Ben's read given
  the phone's position and, with the app in the background, the moved one; then the notification's Stop in the shade,
  after which Ben's read lists nothing, the notification is gone and Ann has no active share. The browser half (three
  browsers, the push, the extension, a member taken out) is `./moq accept tools --spec LocationShareWalk`. Needs the
  debug APK, a `./moq build` binary (or `MOQUI_WALK_PACKAGE=debug`) and python3's websocket-client; the server's log is
  `target/location-walk/server.log`.
- `scripts/android-autofill.sh` (+ `.py`): the autofill service, the share target and the Credential Manager provider
  ([Autofill-Tools §3.12, §3.13](../../plans/archive/Autofill-Tools.md#312-android)). It runs on the emulator when asked, not
  in `./moq test-all` or `accept-all`, and takes about 4 minutes. It serves mr-boss's `VaultAndroidFixtures` on
  `127.0.0.1:18092` and the desktop tools walk's test site on `8621`/`8622`, both through `adb reverse`. It makes the
  app Android's autofill service and sets Chrome to "Autofill using another service". The walk fills Chrome's sign-in
  form from a process the OS started (the finger, the TOTP code on the clipboard). It saves a sign-up as a new sign-in
  from the OS's offer (turning the save screen) and updates a password. It checks that the vault opened in the
  service's own process locks with the phone's lock (the next fill asks again). It shares a link to today's note and a PNG from
  the Files app to Files, and checks both on the server. It makes the app the preferred credential service in
  Settings, gets a password through the provider's sheet, and makes and uses a passkey on `http://localhost`, verifying
  the assertion. With `--desktop-passkey FILE` it signs in with a passkey the desktop app made in a web tab. The
  site's item is for `http://localhost`: Android names a browser's site without its port. Evidence goes to
  `target/android-checks/<date>-autofill/`. It sets the PIN and clears it at the end.
- `scripts/android-vault.sh` (+ `.py`): the vault's device memory on the phone (Mobile-Desktop-Exit-Checks V5-2, V5-5,
  V5-6 and V5-7), on the emulator when asked (not in `./moq test-all` or `accept-all`; about 15 minutes, five of them
  V5-6's wait, which `--skip-taken-off-open` leaves out). It serves mr-boss's acceptance spec `VaultAndroidFixtures`
  (vault.droid with a password and single-use codes) on `127.0.0.1:18091`, reached through `adb reverse`; installs the
  debug APK with its data cleared; sets the PIN and enrolls a fingerprint in Settings (`adb emu finger touch`) before
  the app starts; and drives the app over its WebView's DevTools socket and Android's own UI: the vault key, a
  shared-key vault and an item made in Commons › Vault; Remember for an hour (the app's dialog's words, the
  BiometricPrompt by the finger); Home and back locking it; Open from this device by the finger and by the PIN; Not now,
  the 30-second pause, no answer in a minute, the prompt cancelled; the power button; a second fingerprint; the page's
  Lock and sign-out forgetting the memory; the device taken off the list (with the app stopped, and while open from
  memory) and revoked with the app stopped. Each step keeps a screenshot, the logcat and its note in
  `target/android-checks/<date>-vault/`; it clears the screen lock at the end. Needs mr-boss and mr-mantle in
  `runtime/components/addon`, a `./moq build` binary and python3's websocket-client.
- `scripts/android-md6.sh` (+ `.py`, `android_drop_relay.py`): the exit checks MD6 on the emulator
  (Mobile-Desktop-Exit-Checks MD6), when asked (not in `./moq test-all` or `accept-all`; about half an hour). It serves
  mr-boss's acceptance spec `MobileAndroidFixtures` (md6.droid with a password and single-use codes, md6.peer, their
  rooms, Inbox threads and hosted mail accounts, the sends kept by the server) twice, on `127.0.0.1:18301` and `:18401`
  with call media on; puts a relay before the first (`:18311`, through `adb reverse`) that cuts every connection for
  offline, which airplane mode alone does not, or drops the answers of POSTs for MD5's lost answers; installs the debug
  APK with its data cleared; signs Chromium in as md6.peer; and walks MD4 2, 3, 4, 5 and 8 and MD5 1, 5 and 6 offline
  (airplane mode and the relay cut; a restart is a swipe from the recent apps), the process killed mid-queue and
  WorkManager's background send with the app closed, a second account on the second server and the switch, rings on a
  PIN-locked phone by UnifiedPush (ntfy: Answer and the audio each way, the hang-up, Decline swiped away, the caller's
  cancel, Doze), the revocation offline, and with `MOQUI_MD6_UPGRADE_APK` an upgrade by `adb install -r`. Each step keeps
  a screenshot, the logcat and its note in `target/android-checks/<date>-md6/`. Needs ntfy installed and opened once and
  the internet (ntfy.sh), mr-boss and mr-mantle in `runtime/components/addon`, a `./moq build` binary and python3's
  websocket-client.
- `scripts/android-comms.sh` (+ `.py`; the helpers it shares with the MD6 walk are `scripts/android_walk.py`): the
  Comms checks of plans/Testing-Needed.md on the emulator, when asked (not in `./moq test-all` or `accept-all`). It
  serves mr-boss's acceptance spec `CommsAndroidFixtures` (a3.droid, a3.peer, a3.third and a3.other, their plain and
  encrypted rooms) on `127.0.0.1:18501` with call media on, behind the MD6 walk's relay (`:18511`, through `adb
  reverse`); installs the debug APK with its data cleared; signs three Chromiums in (a3.peer, a3.droid as the desktop,
  a3.third); and walks, by step (`MOQUI_COMMS_STEPS`, or `hold` to start everything and run steps by hand): the phone
  layout (the composer above the keyboard, a long press's vibration and the page's own, Back's order, Attach › Camera
  and the photo picker), notifications by UnifiedPush and DebugRingReceiver open, in the background, swiped away, in
  Doze and after a reboot (each one's time to the screen), a burst, out of order, read on the desktop, offline, an
  encrypted room, Reply and Mark read in the shade, calls with a browser (voice to video and back, encrypted,
  picture-in-picture, the screen off, a server page, the renderer killed, a second call held and swapped, Wi-Fi off
  and on), and the messaging steps (a voice note, Send later, view-once, events, photos and their EXIF, faces, invite
  links, location, screen security). Each step keeps a screenshot, the logcat and its note in
  `target/android-checks/<date>-comms/`. ntfy.sh takes 250 messages a day from one address: the notification steps
  send about 260 at their default counts (`MOQUI_COMMS_SOAK`, `MOQUI_COMMS_BURST`); `MOQUI_COMMS_PUSH=0` and
  `MOQUI_COMMS_RING_LOCKED=0` run what can go without a push service. Needs ntfy installed and opened once, mr-boss
  and mr-mantle in `runtime/components/addon`, a `./moq build --debug` binary and python3's websocket-client and
  Pillow.
- `scripts/android-phone.sh` (+ `.py`): the phone APK (`./moq android build --phone`) on the emulator's own telephony,
  when asked (not in `./moq test-all` or `accept-all`). It serves mr-boss's acceptance spec `PhoneAndroidFixtures`
  (a4.phone, its Blocked number and prefix, no SIM bridge on) on `127.0.0.1:18601`, reached through `adb reverse`;
  installs the phone APK with its data cleared and no permission granted; signs a Chromium in as a4.phone (the
  desktop); and walks, by step (`MOQUI_PHONE_STEPS`, or `hold`): the roles (the app's dialog, Android's, the
  permissions), SIM texts by `adb emu sms send` (written and notified, sent, Reply and Mark read in the shade, a Blocked
  sender, a code on a PIN lock screen, `sms:` and `smsto:`, a call declined with a text, a send cut off by `kill -9`
  answered uncertain, the role lost), SIM sync (the rooms, a desktop send by a `simSend` push, "Waiting for your
  phone", a read on the desktop, the import again), carrier calls by `adb emu gsm call` (the ring on a locked phone,
  Mute, the keypad, Hold, Add call, Swap, Merge, a call out from the Dialer and from the keypad with no account) and the
  screening (the Blocked number and prefix, silence unknown, a desktop block) and Recents. With `MOQUI_WALK_NTFY`, the
  port of a local ntfy server the ntfy app has as its default server, the server pushes to it (`push/web@allow-loopback`,
  set for the run) and the debug app takes its plain-http endpoint; `scripts/android-comms.sh` takes it too. It gives
  the SMS and phone roles back to the phone's own apps at the end. No step dials an emergency number. Needs mr-boss and
  mr-mantle in `runtime/components/addon`, a `./moq build --debug` binary and python3's websocket-client.
- `VaultConfirmTest` (instrumented, as above): the vault's device memory dialog (`VaultConfirm.kt`) over the app's
  activity: its words are the app's strings with the time and the account line, Remember is not enabled at first,
  Open is yes, Not now and no answer are no, and an action it does not know asks nothing. One test, last of the run
  (or alone, `-e class org.moqui.mobile.VaultConfirmTest`): the runner finishes the activity after it, which ends the
  app's process.
- `scripts/android-screen-share.sh` (+ `.py`): the acceptance walk of the native screen share, on the emulator when
  asked (not in `./moq test-all` or `accept-all`). The `.sh` serves the fixture `CallClientFixtures` with call media
  on, installs the debug APK with its data cleared, starts a Chromium with fake media devices, and signs the app and
  Chromium in as its two users ([the runbook](../../scripts/android-screen-share.md)). The `.py` drives both over their DevTools
  sockets: a call, the share with consent through `appops`, fresh decoded frames of that screen leg in Chromium in
  portrait and landscape, Stop, a leave while sharing, then the same share in an encrypted (SFrame) call. It restores
  the emulator's `PROJECT_MEDIA` mode and rotation on exit. Needs a WebView and Chromium with `RTCRtpScriptTransform`
  for the encrypted part and python3's websocket-client.
