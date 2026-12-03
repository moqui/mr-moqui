# mr-game — a native 3D client for MR Moqui on Bevy

Status: proposal, first pass, December 3, 2026. Nothing is built and the `mr-game` repository does not exist yet; the
name is a working one. The user's decisions of December 3 are in [§13](#13-decisions). Names of crates and files in this
repository are checked against the tree; anything marked *proposed* does not exist, and *unverified* has not been tried.

Sections: [1 summary](#1-summary) · [2 why](#2-why-native-first) · [3 relations](#3-relation-to-what-exists) ·
[4 architecture](#4-architecture) · [5 browser](#5-the-browser-in-the-game) · [6 server](#6-what-the-server-provides) ·
[7 AR and XR](#7-ar-and-xr) · [8 platforms](#8-platforms-and-building) · [9 testing](#9-testing) ·
[10 dependencies](#10-dependencies-and-licences) · [11 NVForever](#11-what-nvforever-shows) ·
[12 phases](#12-phases) · [13 decisions](#13-decisions)

---

## 1. Summary

- **A separate application**, a client of an MR Moqui server, in its own repository. It is not the desktop app
  ([moqui-desktop](../../crates/moqui-desktop/README.md)) or the mobile app ([moqui-mobile](../../crates/moqui-mobile/README.md)),
  and it changes neither.
- **Native first, on [Bevy](https://bevyengine.org)** (Rust, wgpu on Vulkan, Metal and DX12). The app owns its window
  and its frame loop. A browser version, on three.js or on Bevy's own WebGPU build, comes later and only if there is
  demand for one.
- **Web screens inside the game.** A virtual terminal in the world names a screen. Using the terminal opens that
  screen, the real one at its real URL and signed in as the player, in a browser window over the game. The same page
  can show on the terminal's own surface in the world.
- **The server stays the system of record.** Authorization is the screens' and services' own; the game shows what the
  signed-in user may see and never decides access itself.
- **mr-three is unchanged.** [IronStone THREE](../../runtime/components/addon/mr-three/README.md) keeps its three.js design
  for the browser. mr-game starts with a neutral world of its own; whether it later draws mr-three's town, or shares its
  world data, is decided then.

## 2. Why native first

- **Doing more on the hardware a person has.** Native rendering has no JavaScript scene graph and no WebGL validation
  layer, keeps memory and threads under the app's control, and can stop drawing entirely when nothing moves. The gain
  is mostly CPU, memory and battery; a GPU-bound scene gains less. The numbers are measured in G0, not assumed: the
  desktop app already ships Chromium with WebGPU, so the fair comparison is the same scene in Bevy against three.js in
  that Chromium.
- **AR and XR.** Phone AR and headsets are common business requests (a facility's locations and stock on the camera
  view, a machine's readings on the machine, a packer's instructions on the box) and useful at home. Native is the
  stronger path: iOS has no WebXR AR, headsets speak OpenXR, and the camera and pose APIs (ARCore, ARKit) are native.
  See [§7](#7-ar-and-xr).
- **Richer interfaces generally.** Large data sets drawn in 3D (a warehouse with every location's fill, a plant's
  equipment with live state, a map with stacked overlays), and interfaces that are not pages.
- **Room for play.** The apps come first, but the world, its rules and its state are shaped so real gameplay, and
  games of mr-game's own with the apps inside them, can be added later without a rewrite ([§4.2](#42-the-app)).
- **One language with the server.** Logic that both sides need (a layout's rules, a walk grid, positions, the reading
  of a server's answers) is a Rust crate used by the server's components and by the game.

What it is not: a replacement for `/qapps`, the TUI or the apps. Nothing requires 3D; every task the game offers has a
route in the ordinary apps.

## 3. Relation to what exists

| Piece | Relation |
| --- | --- |
| [moqui-client](../../crates/moqui-client/README.md) | Reused as is: accounts, the device's login key and its key store, password and SSO sign-in, the proxy that adds the key to a page's requests, the reconnecting sockets, LAN reach. It has no Tauri and builds for Android |
| [moqui-client-tauri](../../crates/moqui-client-tauri/README.md) | Not used (Tauri). Its `scheme` module is the model for the game's own scheme handler ([§5.3](#53-signing-in-and-requests)) |
| moqui-desktop, moqui-mobile | Unchanged. Their link policy and CEF pinning are the model for the game's |
| mr-three | Unchanged ([§1](#1-summary)). Its server-side design (layouts as data, doors answered by the screens' own authorization, world-state services, presence with zones) fits a native client as well as a browser one; reuse is open |
| The server | A remote server, as for the desktop app's client mode. The game needs a few small pieces from it ([§6](#6-what-the-server-provides)) |

## 4. Architecture

### 4.1 Two workspaces

The split NVForever uses ([§11](#11-what-nvforever-shows)) and moqui-desktop already follows (outside the server's
workspace so Tauri and CEF stay out of server builds):

| Workspace | Members (*proposed*) | Builds Bevy |
| --- | --- | --- |
| Root | `game-world` (scene and terminal documents, their validation), `game-nav` (walk grid, paths), `game-net` (the server's answers, presence frames), with no renderer and no window | No |
| `app/` | `mr-game` (the binary), `game-browser` (the embedded browser per platform), `game-xr` (later) | Yes |

The root crates are plain Rust that a server component can depend on too, so a rule is written once. Their tests
never compile Bevy, whose cold build takes minutes.

### 4.2 The app

- **Bevy owns the window and the loop** through winit. In a scene where nothing moves the app draws nothing
  (Bevy's reactive update mode), and it stops while minimized or hidden.
- **No ECS in the logic crates.** Bevy's ECS is the app's; the world and server data are plain types in the root
  crates, mapped into entities at the edge (NVForever's `fnv-sim` choice). Gameplay, when it comes, is the same: its
  rules and state in root crates (a `game-sim`, *proposed*) that are tested without a window, with saved state kept
  apart from the server's records.
- **Scenes are glTF** with a small document of our own beside them naming the places that do something: terminals,
  doors, readouts ([§6.2](#62-world-and-terminal-data)).
- **Text, labels and the HUD** in Bevy's UI. Anything that is a working screen is a web page in the browser ([§5](#5-the-browser-in-the-game)).
- **Quality tiers** as in mr-three's §5 (resolution, shadows, idle animation), chosen from a start-up measurement.

## 5. The browser in the game

### 5.1 Two ways to show a page

| | Window over the game | The page on a surface in the world |
| --- | --- | --- |
| What | The terminal's screen, flat and framed, with focus; Esc returns to the game | The same page drawn on the terminal's mesh, read from a distance or in XR |
| Desktop | CEF windowless rendering into a Bevy texture, drawn as a framed quad over the scene | The same texture on the mesh |
| Android, iOS | The platform's WebView as a native view over the game surface | A snapshot of the page, refreshed while near |
| Headsets | None: a page in XR is always a panel in space | CEF's texture on PC VR; on Android-based headsets a WebView drawn into a hardware buffer that Vulkan imports (*unverified*, hard) |

A working screen is always flat and readable: no page in perspective while it is being used, as mr-three's §11
decided for the same reason.

### 5.2 Desktop: CEF windowless

- **The same Chromium as the desktop app.** moqui-desktop pins CEF archives by hash (`cef-archives.sha256`, CEF 154 on
  Chromium 154 today) through `tauri-runtime-cef` and the `cef` crate. The game uses the `cef` crate directly, with
  its own pinned archives, and does not depend on Tauri.
- **Rendering.** A windowless browser paints into a buffer (`OnPaint`) that is uploaded to a Bevy texture, only the
  changed rectangles. The zero-copy path (`OnAcceleratedPaint`, a shared GPU texture) is later, per platform.
- **Input.** Mouse, wheel, keys and touch are forwarded while the window has focus; IME composition, the page's own
  popups (`<select>` lists, `OnPopupShow`), the context menu, file choosers, the clipboard and drag and drop each need
  their handler. These are the bulk of the work and the part to measure in G0.
- **Processes and memory.** Each live page is a Chromium renderer process. Only the open window and the nearest few
  terminals are live; the rest show their last snapshot. The limit is a setting.
- **The sandbox.** moqui-desktop starts CEF with `--no-sandbox` today ([Build-Test](../../docs/Build-Test.md#desktop-app));
  the game should not inherit that without a reason recorded.

### 5.3 Signing in and requests

- The game signs in through `moqui-client` (password with the second factor, or SSO in the system browser) and keeps
  the device's login key in the OS key store, as the desktop client does.
- Pages load from an app scheme the game answers, forwarded to the server through `moqui-client`'s `proxy` with the
  key, so **the page never holds the key**. CEF's scheme handlers and Android's `shouldInterceptRequest` both allow
  this; it is how the desktop and mobile apps already work.
- Only the server's own paths load in the browser. Other links open in the system browser, `mailto:`, `tel:` and
  `sip:` in their handlers, as in moqui-desktop.

### 5.4 Mobile

- **Android:** the game is a NativeActivity or GameActivity (Bevy supports both); the WebView is a view added over the
  game's surface through JNI, shown and hidden with the window (*unverified*). Requests go through the same scheme and
  proxy as in moqui-mobile.
- **iOS:** later, with WKWebView the same way and the Keychain for the key.

### 5.5 Servo, a wildcard

[Servo](https://servo.org) is an embeddable browser engine in Rust that renders to a texture on every platform,
Android included. If it runs the qvt screens well enough it would give one browser everywhere and live pages in XR on
Android headsets. Whether it does is *unverified*; G0 includes a short probe.

## 6. What the server provides

### 6.1 A screen without the shell

A terminal opens one screen, not the `/qapps` shell around it. There is no documented shell-less entry today
([Qvt-Client](../../docs/ui/Qvt-Client.md)). Needed (*proposed*): an entry that renders one screen path in the qvt client
with no header, tray or launcher, its links staying inside it, and its own authorization unchanged. Check first
whether an existing render (`lastStandalone`, the floats the desktop app opens) is close enough.

### 6.2 World and terminal data

What a scene contains and what each terminal opens. Through G2 the client stands alone: a neutral scene (an office or
a warehouse room) in the mr-game repository, glTF plus a JSON list of places (a terminal's screen path, a readout's
service), validated by `game-world`. With the first world (G3) mr-game gains a Moqui component of its own, so an
installation configures its worlds and terminals on the server, the client fetches them, and the same `game-world`
crate validates them on both sides.

### 6.3 Live data in the world

A readout (a count, a level, a status) calls a service over REST as the signed-in user, at a modest rate, and shows
nothing it is refused. The same rule as mr-three's world-state services: counts that mirror a list in the app and are
checked against it.

### 6.4 Later: presence and sound

Other people in the world need a socket of their own (mr-three's N1: a component's socket family with a bounded queue
that drops old frames) and the zone rules of mr-three's §13. Sound in the world is the native audio client already in
[Future-Plans](../Future-Plans.md#desktop-and-mobile-apps) (str0m, Opus, `sframe`), placed in 3D.

## 7. AR and XR

| Target | Path | Status |
| --- | --- | --- |
| Android phone AR | ARCore's C API through the NDK: the camera image as the background texture, the device pose as the camera, planes and anchors | Our own binding; no maintained Bevy plugin known |
| iPhone AR | ARKit through `objc2`: the same pieces | Our own binding, after iOS itself |
| Headsets on OpenXR (Quest, PC VR, Android XR) | `bevy_mod_openxr`, a community crate | *Unverified* against the Bevy version chosen |
| Apple Vision Pro | Compositor Services | Not planned |

- **Anchoring data to things** is the business half: a QR code or marker on a shelf, a machine or a box; a facility
  location's position (mr-three's N8, Mantle's); a geographic position for outdoor work. What is overlaid comes from
  services as in [§6.3](#63-live-data-in-the-world).
- **Pages in AR and XR are panels in space** ([§5.1](#51-two-ways-to-show-a-page)), so a live page as a texture is
  needed there, which is why the desktop path renders off-screen from the start.

## 8. Platforms and building

- **Order:** Linux desktop (the development machines), then Android and AR on it, then macOS and Windows; iOS and
  headsets after.
- **Building:** plain Cargo in the repository, not `./moq`. Bevy pinned exactly (`=`), upgraded in its own commit with
  the shader checks and the image goldens run. CEF downloaded and pinned by hash as moqui-desktop does it. Android
  through the NDK with a small Gradle project, as moqui-mobile and NVForever do.
- **Size:** tens of MB for the binary and CEF's ~100+ MB beside it on desktop, a second copy beside the desktop app's.
- **Patches:** any patched crate is vendored with a note of what changed and why, and dropped when upstream has it.

## 9. Testing

- **Root crates:** ordinary `cargo test`, no GPU.
- **Shaders:** WGSL compiled by naga on the CPU in `cargo test`, for any shader of our own.
- **Rendering:** a headless wgpu render of a test scene compared with a golden image by a similarity score (SSIM) with
  masks, on machines with a GPU; skipped where there is none.
- **The browser in the game:** a test against a running development server opens a terminal, checks the page loaded
  signed in, sends a click and a key, and closes it. This is the slowest test and runs as an acceptance test.
- **Speed:** a benchmark mode that flies a fixed route through a scene per quality tier and records frame times, idle
  CPU and memory, compared across builds.

## 10. Dependencies and licences

| Crate | Use | Licence |
| --- | --- | --- |
| `bevy` | Engine | MIT OR Apache-2.0 |
| `wgpu`, `naga` | Through Bevy; naga for the shader checks | MIT OR Apache-2.0 |
| `cef` (and the CEF binaries) | Desktop browser | MIT OR Apache-2.0 for the crate (*unverified*); CEF BSD-3-Clause, Chromium's own notices |
| `rapier3d` | Physics, where a scene needs it | Apache-2.0 |
| `bevy_mod_openxr` | Headsets, later | *Unverified* |
| `moqui-client`, `moqui-lib` | Accounts, sign-in, proxy | This repository's |

Licences are confirmed and versions pinned when each is added, with `cargo-deny` as in mr-moqui. The repository is
CC0 1.0 with the Grant of Patent License ([§13](#13-decisions)).

## 11. What NVForever shows

[NVForever](https://github.com/LootJunkieAzza/NVForever), a clean-room Fallout: New Vegas engine on Bevy 0.20.1, is
evidence that Bevy holds up in a large, agent-built application on Windows, Linux, macOS (Metal) and, experimentally,
Android. It is **GPL-3.0-or-later**, so none of its code, including its patches to Bevy crates, is copied into
mr-game; what it teaches is taken as ideas:

- Bevy in a workspace of its own, the logic crates never compiling it.
- Exact pins, and upgrades in their own commit with a full check run. It moved from 0.19 to 0.20 within two months
  and patches nine Bevy, wgpu and winit crates, so upgrade work is a standing cost of Bevy before 1.0.
- Shader checks on the CPU with naga (`engine/nvf-shader-tests`), and wgpu's `noop` device for tests without a GPU.
- An image comparator with SSIM, colour error, masks and tiles (its parity lab).
- A benchmark mode: scripted camera routes per quality preset, frame-time graphs.
- A dependency table with the licence and the reason for every crate (`docs/design/dependencies.md`).
- Android through winit's NativeActivity and the NDK, with the platform gaps it hit (cursor grab, input admission).

Most of its size is Fallout's formats, rules and a large renderer's extras (FSR, DLSS, HDR output); none of that is
needed here. mr-game's art is glTF, which stock Bevy loads.

## 12. Phases

| Phase | Deliverable | Done when |
| --- | --- | --- |
| G0 Spike (desktop) | On Linux: a room in glTF with one terminal; sign-in through `moqui-client`; the terminal opens a real screen through CEF windowless as a window over the game, the same page on the terminal's mesh; input with IME and a `<select>`; reactive drawing. The same room in three.js in the desktop app's Chromium, for comparison. A Servo probe on one qvt screen | A screen is used from the game end to end; idle CPU, memory, input latency and frame times are recorded for both renderers; the Servo result is written down |
| G1 Android | The same room on a phone, the WebView over the game, the key through the proxy | The terminal's screen is used on a phone; battery and memory recorded |
| G2 AR probe | ARCore on Android: the camera, the pose, one readout anchored to a QR code, its terminal's screen opened from it | A readout stays on its code while the phone moves, and opens its screen |
| G3 A first world | mr-game's component on the server: the world and terminal data, the screen-only entry ([§6.1](#61-a-screen-without-the-shell)); the scene and terminal documents fetched and validated; several terminals and readouts on live data; the HUD; quality tiers | A world configured on the server opens the right screen at each terminal for each user, and readouts match the apps' lists |
| G4 macOS, Windows | The desktop path on the other two, CEF pinned for each | The G0 checks pass on both |
| Later | Presence and sound ([§6.4](#64-later-presence-and-sound)), iOS, headsets on OpenXR, gameplay, mr-three's town drawn natively, a browser version if asked for | Each its own design |

G0 is the decision point: if the browser in the game, or the efficiency gain, does not hold up, the plan is revisited
before anything else is built.

## 13. Decisions

| Decided December 3, 2026 | Notes |
| --- | --- |
| A separate app in its own repository, `mr-game` for now | Not the desktop or mobile app; mr-three left as it is |
| Native first on Bevy; a browser version only on demand | [§2](#2-why-native-first) |
| Web screens open inside the game through an embedded browser | [§5](#5-the-browser-in-the-game) |
| The first world is a neutral test scene of mr-game's own | Drawing mr-three's Millrace is decided later |
| Client-only at first; a server component comes with the first world (G3) | [§6.2](#62-world-and-terminal-data) |
| Business first, with room for gameplay and games of its own later | Logic and game state in root crates without Bevy ([§4.2](#42-the-app)) |
| After the Linux spike: Android, then AR on it, then macOS and Windows | [§12](#12-phases) |
| CC0 1.0 with the Grant of Patent License | As mr-moqui and its components |
| CEF windowless for the desktop browser | One Chromium, as the desktop app; pages in the world and in XR. G0 measures it |

