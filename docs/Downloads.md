# Downloads

What a release of MR Moqui offers to download, what each file is for, and what to know before using it.

> **These are development builds, for trying MR Moqui out and for developing with it.** They come with no assurance that
> they are fit or safe for any use, they have no production signature, and nobody supports them
> ([Read this first](../README.md#read-this-first)). To run MR Moqui for real, build it yourself from the source you
> have customized and checked, or use the build of someone who stands behind theirs.
>
> **Do not trust a production-signed app, in any app store, that claims to be Moqui or MR Moqui.** The project publishes
> none ([Signed-Builds](Signed-Builds.md#what-the-project-signs)).

A release has a small set of builds, made by `./moq release-archives` ([Build-Test, Release archives](Build-Test.md#release-archives));
every other system, package or option is built from the source archive or a clone ([Build](Build-Test.md#build)).
`<version>` below is the release's version (`0.1.0`).

## The files

| File | What it is |
|---|---|
| `mr-moqui-<version>-source.tar.gz` | The source of the release: the framework, each component at its released revision, the vendored Rust crates and npm packages, the embedded Postgres payloads, and the source of the GPL helper. Builds offline ([Offline source release](Build-Test.md#offline-source-release)) |
| `mr-moqui-<version>.cdx.json` | The inventory of the third-party components in the server and the ML helper, as CycloneDX JSON: each crate, JavaScript library and bundled program with its version, license and sum |
| `mr-moqui-<version>-linux-x86_64.tar.gz` | The server for Linux on x86-64: a runtime directory with the `moqui` binary (the Maximal package: every feature, embedded Postgres, the dev tools) and its ML and GPL helpers. Needs glibc 2.39 or later: Ubuntu 24.04 or later, Debian 13, Fedora 40 or later, RHEL 10. The embedded Postgres brings its libraries. `README.txt` in it says how to start it the first time |
| `mr-moqui-<version>-macos-aarch64.tar.gz` | The same server for macOS on Apple silicon (M1 and later) |
| `mr-moqui-desktop-<version>-linux-x86_64.flatpak` | The desktop app for Linux on x86-64, as a Flatpak for any distribution ([below](#the-desktop-app-on-linux)) |
| `mr-moqui-desktop-<version>-macos-aarch64.dmg` | The desktop app for macOS on Apple silicon, signed ad hoc: no certificate, not notarized by Apple (below) |
| `mr-moqui-mobile-<version>-android.apk` | The Android app (Android 8.0 or later), "MR Moqui Dev", signed with a development key (below) |
| `moqui-ml-helper-<version>-linux-x86_64-vulkan.tar.gz` | The ML helper alone, for a Linux machine with a GPU that serves local models to a server elsewhere ([Ml-Helper, Standalone](interfaces/Ml-Helper.md#standalone)). The server archives already carry it |
| `SHA256SUMS`, `<file>.sha256`, `SHA256SUMS.sig` | The files' SHA-256, and the project's signature of the list ([below](#check-what-you-downloaded)) |
| `<file>.torrent` | The same file by BitTorrent ([below](#where-to-download)), in the releases that have them |

## Where to download

[release-homes](https://github.com/moqui/mr-moqui/blob/master/docs/release-homes) lists the addresses that have a
release's files, in the order to try them; a file's address is the release's and then the file's name. Each has the same
files, and a file from any of them, or from a torrent, is checked the same way ([below](#check-what-you-downloaded)).

**By BitTorrent**, in a release that has `.torrent` files: open the file's `.torrent` in a
client. The addresses above are its web seeds, so it downloads whether or not anyone else is sharing it, and the client
checks each piece. It was tried with aria2, Transmission and libtorrent, which qBittorrent and Deluge are built on.

- **To help serve a release**, leave the file in the client once it is there; that is all a seeder is.
- **Others see your address.** A torrent client looks for other computers with the same file, and those it finds see your
  network address and which file you want. A download from one of the addresses shows it to that host alone.
- With Transmission, leave its own download speed limit off: with one, version 4.1.0 beta 2 stopped short of the end of a
  download from web seeds alone.

## Check what you downloaded

In the directory of the download, with `SHA256SUMS` and `SHA256SUMS.sig` beside it:

1. The list is the project's. Take the release's public key,
   [release-signers](https://github.com/moqui/mr-moqui/blob/master/docs/release-signers), from the project's code
   repository rather than from beside the download, then (OpenSSH 8.0 or later; Windows, macOS and Linux have it):

   ```sh
   ssh-keygen -Y verify -f release-signers -I mr-moqui -n mr-moqui-release -s SHA256SUMS.sig < SHA256SUMS
   ```

   It answers `Good "mr-moqui-release" signature for mr-moqui`.
2. The file is the one in the list: `sha256sum --ignore-missing -c SHA256SUMS` (macOS `shasum -a 256 --ignore-missing
   -c SHA256SUMS`).

The two together say that the file is the one the project published. They say nothing about whether it is fit or safe to
use. A checksum alone says only that the download is whole: whoever could replace a file could replace its checksum.
What nothing here shows is that the binaries were built from the released source; for that, build them yourself. The
source archive's `vendor/revisions.txt` names the commit of each repository in it.

## Before you use them

- **The built-in browser.** The desktop app can open websites in its tabs on its own copy of Chromium, the version
  the app was built with, once you turn that on ("Websites in tabs…" in the tray). Until the project's update pipeline follows Chromium's security releases, that copy can fall
  behind them. Links from the app open in your regular browser by default; if you turn on "Open the
  app's links to websites there too" as well, use the built-in browser for your MR Moqui servers and sites you trust, and your
  regular browser for the public internet.
- **The macOS app has no production signature.** It is signed ad hoc, with no certificate, and is not notarized, so
  macOS refuses to open it at first: open it once, then choose Open Anyway in System Settings › Privacy & Security. For the server
  archive, clear the download mark from the unpacked directory before running it:
  `xattr -dr com.apple.quarantine mr-moqui-<version>-macos-aarch64`.
- **The Android app has a development signature.** Android asks you to allow your browser or file manager to install
  unknown apps. An update installs only when it was signed with the same key: if Android refuses a newer one, remove the
  app first, with its data. Google is starting to block apps whose developer is not registered with it, on certified
  devices, and this app is not registered: where that holds (all countries in 2027, by its plan) it installs only with
  `adb`, or after you turn on what Google calls the advanced flow, which takes a day
  ([Google's page](https://developer.android.com/developer-verification)).
- **Notifications of the Android app.** The app has no Firebase, Google's push service. For calls and messages while it is
  closed, the phone needs a UnifiedPush app such as ntfy: install it and open it once, and the app uses it. A build of
  your own can have Firebase ([Android app](Build-Test.md#android-app)).
- **For real use, build your own**, from the source archive or a clone: you customize it
  ([Moq your apps](dev/Customizing.md)), choose the package (`./moq build --enterprise` for external databases,
  [Packages](Build-Test.md#packages)), sign the apps with your own keys ([Signed-Builds](Signed-Builds.md)), and rebuild
  for security fixes on your own schedule. Whether the result is fit and safe for your use is yours to decide.
- **Signed builds by others** are listed at [moqui.org/distributions](https://moqui.org/distributions/): each maker's own,
  under their name, and not checked by the project.
- **Other systems and packages** (Linux on ARM, Windows, Intel Macs, the `.deb` and the AppImage, the CUDA ML helper, the Android phone
  APK, a smaller package): build them from the source archive or a clone ([Build](Build-Test.md#build), [Desktop
  app](Build-Test.md#desktop-app), [Android app](Build-Test.md#android-app)).

## The desktop app on Linux

The app is a [Flatpak](https://flatpak.org/setup/): it runs on any distribution that has Flatpak, in a sandbox, and
installs for your account with no root password. In the directory of the download:

```sh
flatpak install --user ./mr-moqui-desktop-<version>-linux-x86_64.flatpak
```

Then start MR Moqui from the applications menu, or with `flatpak run org.moqui.desktop`.

- **The first install** also gets the GNOME runtime the app runs on, about 1 GB, from Flathub, unless another app has
  brought it.
- **A newer release** is installed over it by the same command with the newer file; your data stays. `flatpak update`
  updates the runtime, not the app, which is not on Flathub.
- **What it reaches.** The network, sound, cameras and other devices, your printers, the desktop's wallet and
  notifications. It has no access to your home folder: a file you open or save goes through the desktop's own dialog. Its
  data is in `~/.var/app/org.moqui.desktop`.
- **Backups.** The nightly backup is in the app's own data until you choose a folder, in the tray's backup menu: choose
  one, as removing the app with its data removes those too.
- **Developer tools** (the Dev AIDE and the terminal) work with your files and with programs on your computer, which the
  sandbox keeps from the app. Turning them on in the tray shows one command to run in a terminal, which allows both;
  turning them off takes both back. Allow it only to develop with MR Moqui: until then any flaw in the app stays in its
  sandbox.
- **To remove it:** `flatpak uninstall --user org.moqui.desktop`, with `--delete-data` for its data too.

An app installed from an earlier release's `.deb` keeps its data in `~/.local/share/org.moqui.desktop`, which the
Flatpak does not see: make a backup in that app, and restore it in the Flatpak from the tray, with its backup key.

## Learning of a new release

The desktop and Android apps check once a day for a release newer than themselves, by reading the release tags of the
project's code repository, and tell you once when there is one; the request carries nothing about you
([Privacy](Privacy.md)). They do not download or install it: the notice links to the release's page. A build of your
own checks too, unless you gave it an id of its own: then it checks the repository you name, or none
([Signed-Builds](Signed-Builds.md#ids-and-names)). Turn it off in the account menu's Updates or the desktop tray. A server does
not check by itself.
