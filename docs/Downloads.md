# Downloads

What a release of MR Moqui offers to download, what each file is for, and what to know before using it. A release has
a small set of builds, made by `./moq release-archives` ([Build-Test, Release archives](Build-Test.md#release-archives));
every other system, package or option is built from the source archive or a clone ([Build](Build-Test.md#build)).
`<version>` below is the release's version (`0.1.0`).

## The files

| File | What it is |
|---|---|
| `mr-moqui-<version>-source.tar.gz` | The source of the release: the framework, each component at its released revision, the vendored Rust crates and npm packages, the embedded Postgres payloads, and the source of the GPL helper. Builds offline ([Offline source release](Build-Test.md#offline-source-release)) |
| `mr-moqui-<version>-linux-x86_64.tar.gz` | The server for Linux on x86-64: a runtime directory with the `moqui` binary (the Maximal package: every feature, embedded Postgres, the dev tools) and its ML and GPL helpers. Needs glibc 2.39 or later: Ubuntu 24.04 or later, Debian 13, Fedora 40 or later, RHEL 10; and the libraries `libgssapi_krb5` and `libxml2`, which a minimal system may lack (`sudo apt install libgssapi-krb5-2 libxml2`). `README.txt` in it says how to start it the first time |
| `mr-moqui-<version>-macos-aarch64.tar.gz` | The same server for macOS on Apple silicon (M1 and later) |
| `mr-moqui-desktop_<version>_amd64.deb` | The desktop app for Linux on x86-64 (Debian 13, Ubuntu 24.04 or later): `sudo apt install ./mr-moqui-desktop_<version>_amd64.deb` |
| `mr-moqui-desktop-<version>-macos-aarch64.dmg` | The desktop app for macOS on Apple silicon, with no Apple Developer ID (below) |
| `mr-moqui-mobile-<version>-android.apk` | The Android app (Android 8.0 or later), signed by the project. Install it after allowing your browser or file manager to install unknown apps |
| `moqui-ml-helper-<version>-linux-x86_64-vulkan.tar.gz` | The ML helper alone, for a Linux machine with a GPU that serves local models to a server elsewhere ([Ml-Helper, Standalone](interfaces/Ml-Helper.md#standalone)). The server archives already carry it |
| `SHA256SUMS`, `<file>.sha256` | The files' SHA-256: `sha256sum -c SHA256SUMS` (macOS `shasum -a 256 -c SHA256SUMS`) |

## Before you use them

- **The built-in browser.** The desktop app has a built-in browser (web tabs) on its own copy of Chromium, the version
  the app was built with. Until the project's update pipeline follows Chromium's security releases, that copy can fall
  behind them. Links from the app open in your regular browser by default; if you turn on "Open links to other sites in
  a tab" (the tabs' menu, ⋯, Settings), use the built-in browser for your MR Moqui servers and sites you trust, and your
  regular browser for the public internet.
- **The macOS app has no Apple Developer ID.** The app is signed ad hoc, and is not notarized, so macOS refuses to
  open it at first: open it once, then choose Open Anyway in System Settings › Privacy & Security. For the server
  archive, clear the download mark from the unpacked directory before running it:
  `xattr -dr com.apple.quarantine mr-moqui-<version>-macos-aarch64`.
- **Enterprise and other trusted deployments.** For now we generally recommend building the server and client binaries
  yourself, from the source archive or a clone at the release's tag: you choose the package (`./moq build
  --enterprise` for external databases, [Packages](Build-Test.md#packages)), sign the apps with your own keys, and
  rebuild for security fixes on your own schedule. The downloads here are full-featured builds for trying MR Moqui and
  for small deployments.
- **Other systems and packages** (Linux on ARM, Windows, Intel Macs, the AppImage, the CUDA ML helper, the Android phone
  APK, a smaller package): build them from the source archive or a clone ([Build](Build-Test.md#build), [Desktop
  app](Build-Test.md#desktop-app), [Android app](Build-Test.md#android-app)).

## Learning of a new release

The desktop and Android apps check once a day for a release newer than themselves, by reading the release tags of the
project's code repository, and tell you once when there is one; the request carries nothing about you
([Privacy](Privacy.md)). They do not download or install it: the notice links to the release's page. A build of your
own checks too, whatever system it is for; turn it off in the account menu's Updates or the desktop tray. A server does
not check by itself.
