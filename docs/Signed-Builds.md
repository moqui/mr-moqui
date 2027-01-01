# Signed Builds

How to sign a build of MR Moqui with a key of your own and give it to other people: under your name, with your app id,
by your decision that it is good enough for them. `./moq signing` sets it up and shows what a build gets.

## What the project signs

**The MR Moqui project makes development builds only.** It has no production signing key and publishes no app in any
app store.

| Build of the project's | What its signature is |
|---|---|
| Android APK (`org.moqui.mobile`, "MR Moqui Dev") | A development key, made on the machine that built it. Its certificate is named "Development build from MR Moqui source (not a production signature)". A test release's APK ("MR Moqui Test") has an id and a key of its own, "TEST ONLY - not a release key" |
| macOS app and server | Ad hoc: no certificate, not notarized by Apple |
| Linux Flatpak and server archive | None |
| `SHA256SUMS` of a release | The release's SSH key ([Downloads](Downloads.md#check-what-you-downloaded)). It shows that a file is the one the project published, and says nothing about whether the file is fit or safe for your use |

**Do not trust a production-signed app, in any app store or anywhere else, that claims to be Moqui or MR Moqui.** It is
not the project's. An app that someone else built from this code has that person's or company's name, id and signature
on it, and they answer for it.

A signature says who made a build and that nobody changed it since. It does not say that the software is safe, and there
is no institution behind MR Moqui to say so either ([README](../README.md#read-this-first),
[SECURITY.md](../SECURITY.md#what-we-do-not-claim)).

## Before you distribute one

- **You need no permission.** The code is in the public domain with a patent grant ([LICENSE](../LICENSE.md)): build it,
  change it, sign it, sell it.
- **What you sign is yours to stand behind.** Your users come to you: for support, for security fixes, and when
  something goes wrong. Plan how you will rebuild and get them an update before you need to.
- **Use a name and an id of your own.** People are told to distrust a signed app that calls itself MR Moqui, and two
  apps with one id cannot be on one device.
- **Third-party licenses go along.** The packages carry the notices. `moqui-gpl-helper`, a separate program beside
  `moqui`, is GPL-3.0: whoever distributes it has to offer its source, which the `SOURCE-OFFER` file beside it names
  ([The GPL helper](Build-Test.md#the-gpl-helper)). `--no-gpl-helper`, or `MOQ_PACKAGE_GPL_HELPER=0`, leaves it out.

## Set it up

```sh
./moq signing init --maker "Example Co" --id org.example.yourapp --name "Your App" --android-key
./moq signing       # how each build is signed now, what is missing, the certificate and how long it is valid
```

`init` writes `~/.config/moqui/signing.conf`, readable by you alone, with the usual settings in it, those you did not
give as comments. With `--android-key` it also makes the Android key beside it. Fill in the Apple settings on a Mac.

- **The file** has `NAME=value` lines, read as text and never run. What the environment sets wins over it.
  `MOQUI_SIGNING_CONF` names another file, and `MOQUI_SIGNING_CONF=none` builds without one.
- **Passwords** can each be in a file of their own (`<NAME>_FILE`, its first line). A settings file with a password in
  it that others on the machine can read is refused.
- **Keep keys and passwords out of every repository**, and a copy of them offline.
- `./moq desktop build`, `android build`, `archive` and `release-archives` read it. Development runs (`./moq desktop`,
  `./moq android dev`) do not.

`./moq help signing` lists the settings. Two rules hold whatever the file says:

- A production key signs no app whose id is `org.moqui` or starts with `org.moqui.`: the build stops and names the
  setting to change.
- An app named like Moqui or MR Moqui gets a warning.

### Ids and names

| Setting | What it is |
|---|---|
| `MOQUI_DESKTOP_APP_ID` | The desktop app's id, which names its data folder, its Flatpak and the scheme of its links: three or more parts of lower-case letters and digits (`org.example.yourapp`) |
| `MOQUI_DESKTOP_APP_NAME` | Its name in menus and file names. Some text inside the app still says MR Moqui, which it is built from; change that in your copy of the code |
| `MOQUI_ANDROID_APP_ID`, `MOQUI_ANDROID_APP_LABEL`, `MOQUI_ANDROID_RES` | The Android app's id, name and icon, with more settings in [Another app](../crates/moqui-mobile/README.md#another-app) |
| `MOQUI_ANDROID_PHONE_APP_ID`, `MOQUI_ANDROID_PHONE_APP_LABEL` | The same for the phone APK (`--phone`), when you make both |
| `MOQUI_RELEASE_REPO` | The git repository whose `v<version>` tags your apps check for a newer release. Without it an app with an id of its own does not check, as the project's releases are no update of yours |

**Each server the desktop app signs in to** has to allow its address, for sign-in through an identity provider. The
setting replaces the default list, so name the project's too if they are used:

```xml
<webapp name="webroot" app-redirect-uris="org.moqui.desktop:/sso org.moqui.mobile:/sso org.example.yourapp:/sso"/>
```

The Android app uses `org.moqui.mobile:/sso` whatever its id, which servers allow by default.

## Android

`./moq android build --release` makes an AAB and APKs for each target (`--target aarch64` for phones; `--apk` or `--aab`
for one kind), signed with:

- `MOQUI_ANDROID_KEYSTORE`, a `.jks` or `.p12` file by its absolute path, `MOQUI_ANDROID_KEYSTORE_PASSWORD` and
  `MOQUI_ANDROID_KEY_ALIAS`, and `MOQUI_ANDROID_KEY_PASSWORD` when the key's password is not the store's. `./moq` checks
  that the set is complete.
- **Without a keystore**, this machine's development key, `~/.config/moqui/android-development.p12`, made the first time.
- **A test key of your own**, to keep one key from test release to test release: a keystore whose certificate's name has
  "not a release key" or "not a production signature" counts as a development key, and any id goes with it.
- **`MOQUI_ANDROID_KEYSTORE=none`** builds unsigned, for a signer elsewhere. An unsigned APK does not install.

```sh
./moq android build --release --target aarch64 --aab      # for Google Play
./moq android build --release --apk                       # for a download
"$(ls -d "$ANDROID_HOME"/build-tools/* | sort -V | tail -1)"/apksigner verify --print-certs \
    crates/moqui-mobile/gen/android/app/build/outputs/apk/universal/release/app-universal-release.apk
```

- **If you lose the key, nobody who installed the APK can get an update.** Android takes an update only from the key that
  signed the app, so they would have to remove it, with its data. The same holds between a development build and yours,
  and between development builds of two machines.
- A release build runs Gradle with no daemon, so no process is left with the passwords in its environment.
- A prerelease version (`0.2.0-rc1`) has its release's version code, so it is built only as an APK, never for Play.

### Developer verification

Google is starting to require that the developer of an app is registered with it, by the app's id and the fingerprint of
its key, before the app installs on certified Android devices. As of December 2026:

- It began on September 30, 2026 in Brazil, Indonesia, Singapore and Thailand, for installs from the larger app stores.
  Google says it will cover all apps, worldwide, in 2027.
- An app that is not registered can then be installed or updated only with `adb`, or after the user turns on Google's
  "advanced flow", which takes a day of waiting.
- You register **your** app with **your** key, in the Play Console or the Android Developer Console: a verified account
  for 25 USD, or a free one that reaches a small number of devices. The project registers nothing for you, and its
  development builds are not registered.

The rules are changing: [Google's page](https://developer.android.com/developer-verification) has the current ones.

### Google Play

In the Play Console, once:

- **Play App Signing:** Google holds the app's signing key; the keystore above is the upload key, which Google can
  reset if it is lost. Register its certificate when the app is created. To offer the same app as a download too, give
  Play this same key as the app's signing key, or its installs and the download cannot update each other.
- **The target SDK:** `targetSdk` in `gen/android/app/build.gradle.kts` (37); Play requires a recent one for new
  apps and updates each August.
- **Declarations:** the full-screen intent (`USE_FULL_SCREEN_INTENT`, for an incoming call: a calling app), the
  foreground service of type `phoneCall` (`FOREGROUND_SERVICE_PHONE_CALL`, an ongoing call the user answered), each
  with a short video or description of the incoming call, and the foreground service of type `location`
  (`FOREGROUND_SERVICE_LOCATION`, `LocationShareService`): a live location share the user starts in Maps with its
  audience and end, sent while it lasts with a notification and Stop, started only from the app in front, with a short
  video of a share started, its notification and Stop. The app declares `ACCESS_BACKGROUND_LOCATION` and asks for it
  only after a share has started, so that the share goes on after the phone or the service restarts: Play's background
  location declaration applies, with a video of that request ([Mobile-Client, Live
  location](ui/Mobile-Client.md#live-location)).
- **Privacy policy:** one of your own. [Privacy.md](Privacy.md) says what the app keeps and sends, and is the page the
  app's account menu and sign-in open until you change it.
- **Data safety**, from the merged manifest's permissions (`app/build/intermediates/merged_manifest/release/`, which
  has the libraries' too): the app keeps on the device, not shared with anyone but the user's own server, chat
  messages and mail (each account's store, for offline use), contacts' names in them, files attached, and a device key
  (a credential, sealed by the Android Keystore); the microphone (`RECORD_AUDIO`) records calls and voice notes, sent
  to the user's server, and dictation, turned into text on the phone where the user downloaded a model for it and
  otherwise sent to the user's server for that; the camera (`CAMERA`) is for video calls and the photos and videos the
  user takes; photos and videos the user takes or picks to send, and the precise or approximate location of a place
  the user shares, go to the user's server; location (`ACCESS_COARSE_LOCATION`, `ACCESS_FINE_LOCATION`,
  `ACCESS_BACKGROUND_LOCATION`) is collected while a live share the user started is on, also with the app in the
  background under its notification, and sent to the user's server, which shows it to the people the user chose for
  that share until its end (shared: with them, by the user's act; not kept by the server past the share unless the
  user keeps its trail): precise location for an exact share, approximate for an approximate share (the app asks for
  approximate location only for it; where the user allowed precise location, for an exact share or a chat place, the
  phone's fix is precise, and the server rounds it to about 1 km before it is stored or shown, so declare precise
  location as collected whenever precise is asked for at all); the device's name in the user's device list and as a
  chat encryption device, which room members see, is the phone's model; the phone's contacts (`READ_CONTACTS`) are
  read on the phone to search the dialer and to name and picture who texts or calls, and are not sent for that (a
  number the user picks to text or call is); only when the user turns the contacts sync on, the app writes the contact
  books of the user's server to the phone under an account of its own (`WRITE_CONTACTS`) and sends what is added,
  changed or deleted under that account back to the user's server (names, numbers, addresses, photos: declare contacts
  as collected, optional), never the phone's other contacts; `READ_PHONE_NUMBERS`, on Android 12 to 14 alone, tells
  the app whether its calling account is turned on: it reads no phone number with it and sends nothing; a mesh radio
  of the user's own (`BLUETOOTH_SCAN`, declared `neverForLocation`, and `BLUETOOTH_CONNECT`; before Android 12 a scan
  needs `ACCESS_FINE_LOCATION`) is looked for and connected to when the user adds one: what the scan finds stays on
  the phone, and with no network the text of chat messages goes by the radio to the server's radio, or to the other
  person's in a chat of two, encrypted by the radios and not by TLS; with Send my position as this radio's advert on
  (off by default), the position of a live share goes out by the radio too, to every radio in reach; it shows
  notifications (`POST_NOTIFICATIONS`); from Android 17 it asks to use the local network (`ACCESS_LOCAL_NETWORK`, of the
  Nearby devices group) when the user signs in to a server there, adds a Wi-Fi mesh radio, or the server's internet name
  cannot be reached and the app looks for it on the network: what it finds there stays on the phone but for the
  connection to the user's own server or radio; with Firebase, the FCM token goes to the user's server and Google; with a
  UnifiedPush distributor, that app gets an endpoint for each account under a random name; pushes are sealed to the
  account's keys; a build with `MOQUI_ANDROID_TELEMETRY_KEY` sends crash logs and diagnostics (crashes, ANRs, slow frames)
  and, at the level `interaction`, rage and dead taps on native buttons (app interactions) to the user's server or the
  build's `MOQUI_ANDROID_TELEMETRY_ENDPOINT`: declare both as collected, optional, for analytics, and as shared when the
  endpoint is another's ([Mobile-Client, Telemetry](ui/Mobile-Client.md#telemetry)); a build without the key sends none. The WebView sends no metrics (`MetricsOptOut`) and keeps Android's Safe Browsing. Data in transit is
  encrypted (TLS); the user can delete it by signing out on a shared device or removing the account. No backup is made
  (`allowBackup` off).
- **Remote code:** the app shows the user's server's screens in its WebView; whether that is fine under Play's device
  and network abuse policy is a decision for the release ([Mobile-Desktop §9](../plans/archive/Mobile-Desktop.md), Android,
  open).

## macOS

An Apple Developer Program membership gives you a Developer ID Application certificate. In your keychain it is the
`APPLE_SIGNING_IDENTITY`:

- **The desktop app** (`./moq desktop build`): the Tauri CLI signs the app, the `moqui` sidecar and the CEF helpers with
  the hardened runtime and `entitlements.plist`. On a machine with no keychain set up, `APPLE_CERTIFICATE` (a base64
  `.p12`) and `APPLE_CERTIFICATE_PASSWORD` stand in for the identity.
- **The server archive** (`./moq archive`): `moqui`, the ML helper and the GPL helper are signed with the same identity,
  under your desktop app's id.
- **Notarization**, without which macOS warns whoever opens a download: `APPLE_ID`, `APPLE_PASSWORD` (an app-specific
  password) and `APPLE_TEAM_ID`, or `APPLE_API_KEY` and `APPLE_API_ISSUER` (and `APPLE_API_KEY_PATH`). `./moq` checks
  that each set is complete. Prefer the API key for the server archive: with `APPLE_ID` the password is on the command line
  of Apple's `notarytool` while it waits, where other users of that Mac can read it. macOS asks Apple about the server's programs when they first start, as a program outside an
  app bundle has nowhere to keep the answer.
- **Without an identity** they are signed ad hoc, without the hardened runtime: an app with no signature at all does not
  verify, and macOS calls a downloaded one damaged. The build checks that the app's signature verifies.

Nobody has tried signing with a Developer ID yet, as the project has no certificate: what to look at the first time is in
[Testing-Needed](../plans/Testing-Needed.md).

## Linux

`./moq desktop build --bundles flatpak` makes the Flatpak with your id, your name and, in its metadata, who made it. A
Flatpak file and the archives carry no signature: sign the list of your release's files ([below](#a-release-of-your-own)).

## Windows

There is no Windows bundle yet, and nothing in the build reads a Windows certificate.

## Updates inside the desktop app

With `MOQUI_DESKTOP_UPDATER_PUBKEY` (the public key of `cargo tauri signer generate`, or its file) and
`MOQUI_DESKTOP_UPDATER_ENDPOINT` (https addresses, separated by spaces), both or neither, the app updates itself from
your feed. It needs `MOQUI_RELEASE_REPO` too: the app asks the feed only once that repository has a newer `v<version>` tag. `TAURI_SIGNING_PRIVATE_KEY` (the key or its file) and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` sign the packages.
An AppImage, a macOS app and a Windows installer update in place; an app from a Flatpak, a `.deb` or an `.rpm` opens the
release page instead. A lost key ends the updates of every app that has its public half.

## A release of your own

`./moq release-archives` makes the whole set of downloads ([Release archives](Build-Test.md#release-archives)) as yours
when `MOQUI_RELEASE_NAME` is set, which `./moq signing init --name` does. Without it, a release with an app id of your own
stops, as its files and its page would say that they are the project's:

| Setting | What it is |
|---|---|
| `MOQUI_RELEASE_NAME` | The start of the files' names, in place of `mr-moqui` |
| `MOQUI_RELEASE_SIGNERS` | The file with your public SSH key: `<signer> namespaces="<name>-release" ssh-ed25519 AAAA...` |
| `MOQUI_RELEASE_SIGNER` | The signer's name in it, when it is not `MOQUI_RELEASE_NAME` |
| `MOQUI_RELEASE_DOWNLOADS` | The file of your page about the downloads, with `<version>` where the version goes. Without one, a few lines that say who made them, from what, and that the project did not |
| `MOQUI_RELEASE_HOMES` | The file with the addresses your releases are at, one a line with `<version>` in it (the project's is [release-homes](release-homes)), for `--check-homes` and the torrents |

The task takes the components that `addons.xml` names and refuses others, so list yours there, in your copy of the
repository, with your tags `v<version>`. Then `./moq release-archives --sign <your SSH key>`.

A run makes the files of the system it runs on, and `--sign` takes only the whole set: run it on Linux and on a Mac, and
put the files together first. For fewer files, write their `SHA256SUMS` yourself and sign it with
`ssh-keygen -Y sign -n <name>-release -f <key> SHA256SUMS`.

**To be found:** [moqui.org/distributions](https://moqui.org/distributions/) lists builds that other people make and sign,
by pull request to [the site's repository](https://github.com/moqui/moqui-site). The list says who makes each one and
that the project has not checked it.
