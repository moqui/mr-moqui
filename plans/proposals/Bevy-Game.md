# mr-game — a native 3D client for MR Moqui on Bevy

Status: proposal, second pass, December 3, 2026. Nothing is built and the `mr-game` repository does not exist yet; the
name is a working one. The user's decisions of December 3 are in [§13](#13-decisions); what this pass recommends beyond
them is in [§14](#14-open-for-the-owners-decision), not yet decided. The second pass checked the first against this
repository, against NVForever's repository, and against other projects' repositories and crates.io as read on
December 3, 2026. Names of crates and files in this repository are checked against the tree; anything marked
*proposed* does not exist, and *unverified* has not been tried or was not read again at its source.

Sections: [1 summary](#1-summary) · [2 why](#2-why-native-first) · [3 relations](#3-relation-to-what-exists) ·
[4 architecture](#4-architecture) · [5 browser](#5-the-browser-in-the-game) · [6 server](#6-what-the-server-provides) ·
[7 AR and XR](#7-ar-and-xr) · [8 platforms](#8-platforms-and-building) · [9 testing](#9-testing) ·
[10 dependencies](#10-dependencies-and-licences) · [11 NVForever](#11-what-nvforever-shows) ·
[12 phases](#12-phases) · [13 decisions](#13-decisions) · [14 open](#14-open-for-the-owners-decision)

mr-three's technical design, cited below by section, is
[design-technical.md](../../runtime/components/addon/mr-three/plan/design-technical.md) in the mr-three repository.
mr-three is being built: its [State](../../runtime/components/addon/mr-three/README.md#state) says what runs.

---

## 1. Summary

- **A separate application**, a client of an MR Moqui server, in its own repository. It is not the desktop app
  ([moqui-desktop](../../crates/moqui-desktop/README.md)) or the mobile app ([moqui-mobile](../../crates/moqui-mobile/README.md)),
  and it changes neither.
- **Native first, on [Bevy](https://bevyengine.org)** (Rust, wgpu on Vulkan, Metal and DX12). The app owns its window
  and its frame loop. A browser version, on three.js or on Bevy's own web build (WebGL2; its WebGPU build is still
  experimental), comes later and only if there is demand for one.
- **Web screens inside the game.** A virtual terminal in the world names a screen. Using the terminal opens that
  screen, the real one at its real path and signed in as the player, in a browser window over the game. The same page
  can show on the terminal's own surface in the world.
- **The server stays the system of record.** Authorization is the screens' and services' own; the game shows what the
  signed-in user may see and never decides access itself.
- **mr-three is unchanged.** [IronStone THREE](../../runtime/components/addon/mr-three/README.md) keeps its three.js design
  for the browser. mr-game starts with a neutral world of its own; whether it later draws mr-three's town, or shares its
  world data, is decided then.

## 2. Why native first

- **Doing more on the hardware a person has.** Native rendering has no JavaScript scene graph and no WebGL validation
  layer, and keeps memory and threads under the app's control. The gain is mostly CPU, memory and battery; a GPU-bound
  scene gains less. Two limits on the claim:
  - Drawing only when something changes is not a native gain: mr-three's design already draws on demand, a few frames
    a second when idle and none when hidden ([§5](../../runtime/components/addon/mr-three/plan/design-technical.md#5-rendering-core)).
  - With a page open the game runs Chromium's processes beside its own, so the memory gain is for the world with no
    page open.

  The numbers are measured in G0, not assumed. The fair comparison is the same scene in Bevy against three.js on
  WebGL2, as mr-three designs it ([§4](../../runtime/components/addon/mr-three/plan/design-technical.md#4-libraries-and-vendoring):
  "WebGL2 now, WebGPU later"), in the desktop app's Chromium; three.js's WebGPU renderer is a second point.
- **AR and XR.** Phone AR and headsets are common business requests (a facility's locations and stock on the camera
  view, a machine's readings on the machine, a packer's instructions on the box) and useful at home. Native is the
  stronger path: Safari on iOS has no WebXR, headsets speak OpenXR, and the camera and pose APIs (ARCore, ARKit) are
  native. See [§7](#7-ar-and-xr).
- **Richer interfaces generally.** Large data sets drawn in 3D (a warehouse with every location's fill, a plant's
  equipment with live state, a map with stacked overlays), and interfaces that are not pages.
- **Room for play.** The apps come first, but the world, its rules and its state are shaped so real gameplay, and
  games of mr-game's own with the apps inside them, can be added later without a rewrite ([§4.2](#42-the-app)).
- **One language with the server.** Logic that both sides need (a layout's rules, a walk grid, positions, the reading
  of a server's answers) is a Rust crate used by the server's components and by the game.

What it is not: a replacement for `/qapps`, the TUI or the apps. Nothing requires 3D; every task the game offers has a
route in the ordinary apps. That route is also the answer for a person who uses a screen reader, which cannot read a
page drawn into a texture ([§5.6](#56-policy-profiles-and-updates)).

## 3. Relation to what exists

| Piece | Relation |
| --- | --- |
| [moqui-client](../../crates/moqui-client/README.md) | Reused as is: accounts, the device's login key kept in memory over a key store the host supplies, password and SSO sign-in, the proxy that adds the key to a page's requests, the reconnecting sockets and the pages' sockets by id, LAN reach, device modes. It has no Tauri and builds for Android. It is unpublished, so the game depends on it by path ([§4.1](#41-the-repository-and-its-workspaces)) |
| What a host of moqui-client writes | The game is a third host, after the desktop and mobile apps, and writes what they wrote: the OS key store behind `keys::KeyStore` (moqui-desktop uses `keyring-core` with a store per OS, `src/client/keystore.rs`; moqui-mobile the Android Keystore in Kotlin), `ClientHost`, the scheme handler, and the page bridge ([§5.4](#54-the-page-bridge)) |
| [moqui-client-tauri](../../crates/moqui-client-tauri/README.md) | Not used (Tauri). Its `scheme` and `sockets` modules are the model for the game's own. Whether their Tauri-free part moves down into moqui-client for all three hosts is open ([§14](#14-open-for-the-owners-decision)) |
| moqui-desktop, moqui-mobile | Unchanged. Their link policy, CEF pinning and page bridge (`src/bridge.js`) are the model for the game's |
| mr-three | Unchanged ([§1](#1-summary)). Its server-side design (layouts as data, doors answered by the screens' own authorization, world-state services, presence with zones) fits a native client as well as a browser one; reuse is open |
| The server | A remote server, as for the desktop app's client mode. The game needs a few small pieces from it ([§6](#6-what-the-server-provides)) |

## 4. Architecture

### 4.1 The repository and its workspaces

The split NVForever uses ([§11](#11-what-nvforever-shows)) and moqui-desktop already follows (outside the server's
workspace so Tauri and CEF stay out of server builds):

| Workspace | Members (*proposed*) | Builds Bevy |
| --- | --- | --- |
| Root | `crates/game-world` (scene and terminal documents, their validation), `crates/game-nav` (walk grid, paths), `crates/game-net` (the server's answers, presence frames), with no renderer and no window; from G3 the component's own crate at the root | No |
| `app/` | `mr-game` (the binary), `game-browser` (the embedded browser per platform), `game-xr` (later) | Yes |

- **Where it is checked out** (*proposed*, [§14](#14-open-for-the-owners-decision)): `runtime/components/addon/mr-game`,
  pulled in lockstep with the framework as the other components are. From G3 the repository is also a Moqui component,
  and an add-on component's crate is a `Cargo.toml` beside its `component.xml` that `./moq build` links into the
  server through `target/moqui-app` ([Native-Components](../../docs/dev/Native-Components.md)). That crate depends on
  the `game-*` crates and never on `app/`, so no server build compiles Bevy or CEF. Until G3 there is no
  `component.xml` and `./moq build` passes the directory by.
- **The root crates are plain Rust** that a server component depends on too, so a rule is written once. Their tests
  never compile Bevy, whose cold build takes minutes. They are kept buildable for wasm32, so a browser client
  (mr-three) could use them later.
- **`app/` depends on `moqui-client`** by path into this repository's `crates/`, so on the revision of mr-moqui it is
  checked out in.

### 4.2 The app

- **Bevy owns the window and the loop** through winit. In a scene where nothing moves the app draws nothing: Bevy's
  reactive update mode with no timer (`WinitSettings::desktop_app()` still updates every five seconds while focused),
  woken by input, by a server answer, and by a page that painted ([§5.2](#52-desktop-cef-windowless)). What it does
  while minimized or hidden is measured in G0.
- **No ECS in the logic crates.** Bevy's ECS is the app's; the world and server data are plain types in the root
  crates, mapped into entities at the edge (NVForever's `fnv-sim` choice). Gameplay, when it comes, is the same: its
  rules and state in root crates (a `game-sim`, *proposed*) that are tested without a window, with saved state kept
  apart from the server's records.
- **Scenes are glTF** with a small document of our own beside them naming the places that do something: terminals,
  doors, readouts ([§6.2](#62-world-and-terminal-data)).
- **Text, labels and the HUD** in Bevy's UI, and little else. Anything that is a working screen is a web page in the
  browser ([§5](#5-the-browser-in-the-game)). The reason is practical: Bevy's UI changes between releases and has no
  IME composition handling of its own ([§11](#11-what-nvforever-shows)), so a form in it is a form to rewrite. HUD
  text is in the user's locale, which the server gives.
- **Sign-in** needs a form before any page can load. In G0 it is the console prompt `moqui tui --server` uses
  (`moqui_lib::remote_login`) or SSO in the system browser; a form in the game comes with the first world.
- **Only the plugins the app uses.** Bevy's unused plugins cost frame time and build time; default features are
  trimmed and the rest switched off.
- **Quality tiers** as in mr-three's [§5](../../runtime/components/addon/mr-three/plan/design-technical.md#5-rendering-core)
  (resolution, shadows, idle animation), chosen from a start-up measurement.

## 5. The browser in the game

### 5.1 Two ways to show a page

| | Window over the game | The page on a surface in the world |
| --- | --- | --- |
| What | The terminal's screen, flat and framed, with focus. Esc goes to the page, which uses it itself (`moqui.back` closes its dialogs and layers); the frame's close button, and a key chord the page does not use, return to the game | The same page drawn on the terminal's mesh, read from a distance or in XR |
| Desktop | CEF windowless rendering into a Bevy texture, drawn as a framed quad over the scene | The same texture on the mesh |
| Android, iOS | The platform's WebView as a native view over the game surface | A snapshot of the page, refreshed while near (a WKWebView gives a snapshot and no texture) |
| Headsets | None: a page in XR is always a panel in space | CEF's texture on PC VR. On standalone headsets (Quest, Android XR, Pico) an OpenXR surface swapchain (`XR_KHR_android_surface_swapchain`): the runtime gives an Android `Surface`, the WebView draws into it, and the headset's compositor shows it as a quad layer. The page is then a layer over the scene, not a texture in it (*unverified*) |

A working screen is always flat and readable: no page in perspective while it is being used, as mr-three's
[§11](../../runtime/components/addon/mr-three/plan/design-technical.md#11-screens-in-the-world) decided for the same
reason. A page on a surface is for reading; mr-three's far view is cheaper still (a number or a status drawn from a
service), and a terminal uses that where a summary is enough.

### 5.2 Desktop: CEF windowless

- **The same Chromium as the desktop app.** moqui-desktop pins CEF archives by hash (`cef-archives.sha256`, CEF 154 on
  Chromium 154 today) through `tauri-runtime-cef` and the `cef` crate (`=154.5.0`, Apache-2.0 OR MIT). The game uses
  the same `cef` version with its own pinned archives, does not depend on Tauri, and moves its pin when moqui-desktop
  moves its own, so the project follows one Chromium. The newest `cef` crate (158) follows a CEF beta branch and is
  not the one to take.
- **Starting from what exists.** Three permissive sources do this already, and G0 starts from the first:
  - [`bevy_cef`](https://github.com/not-elm/bevy_cef) (Apache-2.0 OR MIT; 0.15.1 of November 18, 2026, on Bevy `^0.20`
    and `cef =154.5.0`, the desktop app's version): CEF off-screen into a Bevy image on meshes, sprites and UI. Its
    README names mouse, keyboard and touch forwarding, IME, messages between the page and Bevy, a custom scheme for
    local files, and Linux on X11 and Wayland, macOS and Windows. It is a small project. What it does with a page's
    popups, and whether its GPU path covers Linux, are *unverified*.
  - The `cef` crate's own `examples/osr` (winit and wgpu), and its `accelerated_osr` feature, which imports CEF's
    shared texture into wgpu on Linux, Windows and macOS when both use the same GPU.
  - The windowless mode of the `tauri-runtime-cef` this repository vendors
    (`crates/moqui-desktop/patches/tauri-runtime-cef/src/offscreen.rs`).

  Whether mr-game depends on `bevy_cef`, forks it or writes its own from these is G0a's written answer
  ([§14](#14-open-for-the-owners-decision)).
- **The first CEF work on Linux in this project.** The desktop app's CEF checks so far are on a Mac (its one pinned
  archive is macOS arm64), and its Linux run is an open exit check
  ([Mobile-Desktop-Exit-Checks](../Mobile-Desktop-Exit-Checks.md)). G0 does not stand on a proven Linux path.
- **Rendering.** A windowless browser paints into a buffer (`OnPaint`) that is uploaded to a Bevy texture, only the
  changed rectangles. The zero-copy path (`OnAcceleratedPaint`, a shared GPU texture) is the `accelerated_osr`
  feature above, tried in G0 once the buffer path works.
- **Input.** Mouse, wheel, keys and touch are forwarded while the window has focus; key translation from winit, IME
  composition, the page's own popups (`<select>` lists, `OnPopupShow`), the context menu, file choosers, the
  clipboard, cursors, HiDPI scale and drag and drop each need their handler. These are the bulk of the work and the
  part to measure in G0. For a page on a mesh the pointer is cast onto the surface and turned into page coordinates.
- **Fitting CEF into the app.** Each of these is known work that the proposal's first pass did not name:
  - CEF runs its renderer and GPU processes from the app's own executable, so `main` hands those off before Bevy
    starts; macOS needs helper app bundles as well.
  - The app scheme is registered in every process, as a standard, secure, CORS- and fetch-enabled scheme.
  - CEF's message loop is pumped from Bevy's, and a paint wakes a Bevy that is drawing nothing.
  - A page that animates (a spinner, a blinking caret) defeats idle drawing: a page on a mesh has its frame rate
    capped, and one that is far is hidden from CEF.
  - CEF starts once in a process and cannot start again, so it starts at the first terminal used and stays.
- **Processes and memory.** Each live page is a Chromium renderer process. Only the open window and the nearest few
  terminals are live; the rest show their last snapshot. The limit is a setting. A snapshot of a signed-in page is
  kept in memory only, and goes at sign-out, at an account switch and at a lock.
- **The sandbox.** The game runs Chromium with its sandbox, and ships in a form that keeps it. The desktop app shows
  the choice: its `.deb` keeps the sandbox through a setuid `chrome-sandbox`, while its AppImage runs without one
  where AppArmor restricts user namespaces, as Ubuntu does ([Build-Test](../../docs/Build-Test.md#desktop-app),
  SEC-CLI-103 in [Security-Review-Low](../archive/Security-Review-Low.md)). The game takes the `.deb`'s way.

### 5.3 Signing in and requests

- The game signs in through `moqui-client` (password with the second factor, or SSO in the system browser) and keeps
  the device's login key in the OS key store, as the desktop client does.
- **The game is a device of its own:** its own config directory, device name and key, listed in My devices beside the
  user's desktop app and phone, and signed out or revoked alone.
- Pages load from an app scheme the game answers, forwarded to the server through `moqui-client`'s `proxy` with the
  key, so **the page never holds the key**. CEF's scheme handlers and Android's `shouldInterceptRequest` both allow
  this; it is how the desktop and mobile apps load their pages
  ([Desktop-Client](../../docs/ui/Desktop-Client.md#windows-and-schemes)).
- Only the server's own paths load in the browser. Other links open in the system browser, `mailto:`, `tel:` and
  `sip:` in their handlers, as in moqui-desktop.

### 5.4 The page bridge

The scheme is half of what a page needs. The other half is the page bridge, `window.moquiDesktop`, which the desktop
and mobile apps define and the qvt client calls where it is present
([Qvt-Client](../../docs/ui/Qvt-Client.md#in-the-desktop-app)). All of that glue is Tauri's today (`moqui-client-tauri`
`scheme.rs` and `sockets.rs`, moqui-desktop `src/client/sockets.rs`, the mobile app's patched wry), so the game writes
its own, once for CEF and once for Android.

| Member | Why a page needs it | In the game |
| --- | --- | --- |
| `socket(url)` | A WebSocket cannot go through an app scheme and cannot carry the key. The host holds `/notws`, `/callws` and `/termws` and hands their frames to the page (`moqui.openSocket`). Without it a page gets no pushes | Supplied, over `moqui-client`'s `bridge` and `socket` |
| `storageScope` | The app's origin is shared by every server and account, so the page's browser storage is keyed by it | Supplied, with a browser profile per account as well |
| Saving a file | A scheme's answer is whole, so the host saves an attachment or a large file itself | Supplied |
| `outbox`, `drafts` | The offline client's queue and drafts | Absent: the game is not an offline client, and the page then works as it does on the web |
| A request with a body, on Android | Android's WebView hands a scheme no request body, so a page's POST is a bridge command (`scheme_fetch`), and a redirect is answered as a page ([Mobile-Client](../../docs/ui/Mobile-Client.md#androids-webview-and-the-schemes)) | Supplied on Android |

- **How the page reaches the host.** On CEF a page's call can be a request to a path of the app scheme, which sees
  bodies there, and the host's answer back an evaluated call in the page, as the desktop app's socket frames are; that
  needs no code in the renderer process (*unverified*). `bevy_cef` has a message path of its own to weigh against it.
- **An event stream** never ends and a scheme's answer is whole, so it is answered 503 as on the desktop, and the
  page polls.

### 5.5 Screens that do not open in a terminal

Some screens depend on the desktop app's shell, which the game does not have. A terminal that names one opens it in
the desktop app or the system browser, and says so. G0 uses a plain business screen (a list and its detail form).

| Screen | Why |
| --- | --- |
| Encrypted chat rooms, calls | In the desktop client an app window makes no chat crypto device and hands these to the shell (`open_in_shell`); the shell owns every call |
| Vault screens | They run the vault module natively, one session per page; the schemes refuse the server's copy of the module |
| The Terminal | A shell on a remote server asks for the password in the app first |

Which of these the game later takes on is open ([§14](#14-open-for-the-owners-decision)).

### 5.6 Policy, profiles and updates

- **Updates.** An app that ships Chromium ships Chromium's fixes: the bundled browser is patched only by an update the
  user installs (SEC-CLI-103). The game needs an update path before it is given to anyone outside development, and its
  CEF pin follows the desktop app's ([§5.2](#52-desktop-cef-windowless)).
- **Policy.** Remote debugging is off outside development builds. A page's requests for the camera, the microphone,
  location and notifications are refused. New windows, downloads and loads from other hosts follow moqui-desktop's
  rules.
- **Profiles.** A browser profile per account. On a shared device the account's data is deleted at sign-out, as
  `moqui-client`'s `modes` decides for the other apps.
- **Accessibility.** A page drawn into a texture is invisible to a screen reader. Bridging CEF's accessibility tree to
  Bevy's (AccessKit) is later work; until then the route is the ordinary apps ([§2](#2-why-native-first)).

### 5.7 Mobile

- **Android:** the game is a GameActivity, Bevy's default. It draws into a `SurfaceView` inside an ordinary activity,
  so a WebView can be added over it from the UI thread through JNI. A NativeActivity takes the window's surface for
  native code, and a view added to it does not show. How focus and the soft keyboard pass between the WebView and the
  game is *unverified*.
- **Android's requests** go through the scheme and the bridge of [§5.4](#54-the-page-bridge), with the key sealed by
  the Android Keystore as in moqui-mobile. An alternative to weigh in G1 (*unverified*): androidx.webkit can add a
  header by origin to a page's navigations, subresources and `fetch` (`Profile.addCustomHeader`), though not to
  WebSockets. That removes the body problem, but the page is then on the server's own origin and passes by
  `moqui-client`'s proxy, with its LAN path and pinned key.
- **iOS:** later, with WKWebView and the Keychain for the key. Its scheme handler takes an app scheme (it cannot
  intercept http or https), which is what the game uses.

### 5.8 Servo, a wildcard

[Servo](https://servo.org) is an embeddable browser engine in Rust (MPL-2.0), on crates.io since April 2026 (0.8.0 in
November, with a long-term line) and running on Linux, macOS, Windows and Android 13 and later. If it runs the qvt
screens well enough it would give one browser everywhere and live pages in XR on Android headsets. Two things stand
between it and that:

- It renders into an OpenGL context, off-screen or in software, not into a wgpu texture. Reaching Bevy takes sharing
  through external memory, as Slint does per platform, or a CPU copy.
- Its web support is still filling in: IndexedDB is behind a preference, and no one reports Vue 3 on it.

Whether it works is *unverified*; G0 includes a short probe that asks only whether the qvt shell loads and one screen
works.

## 6. What the server provides

### 6.1 A screen without the shell

A terminal opens one screen, not the `/qapps` shell around it. There is no documented shell-less entry today
([Qvt-Client](../../docs/ui/Qvt-Client.md)). Through G2 a terminal therefore shows its screen inside the whole shell,
as a desktop app window does. Needed with the first world (*proposed*): a mode of the shell that renders one screen
path with no header, tray or launcher, its links staying inside it, and its own authorization unchanged. Two existing
pieces are near it and are checked first: the shell's own `screen` floats (`floats.openScreen`, a screen in a
container of its own inside the page), and a `lastStandalone` render, which moves the server's render start down the
path. mr-three has the same question open as its N7
([§20](../../runtime/components/addon/mr-three/plan/design-technical.md#20-framework-and-data-needs)), so one answer
serves both.

### 6.2 World and terminal data

What a scene contains and what each terminal opens. Through G2 the client stands alone: a neutral scene (an office or
a warehouse room) in the mr-game repository, glTF plus a JSON list of places (a terminal's screen path, a readout's
service), validated by `game-world`. With the first world (G3) mr-game gains its Moqui component, so an installation
configures its worlds and terminals on the server, the client fetches them, and the same `game-world` crate validates
them on both sides.

- **A world document is data from a server.** A terminal's screen is a path under the server's app roots, never a
  URL with a scheme or a host, and `game-world` refuses anything else, so a document cannot point the browser
  elsewhere.
- **The server says which terminals open.** A terminal the user may not use is drawn so before it is tried, from an
  answer the server gives by asking the screen's own authorization, as mr-three's door manifest does
  ([§9.2](../../runtime/components/addon/mr-three/plan/design-technical.md#92-doors)); the game does not find out
  from a refused page.
- **Names close to mr-three's.** The place document follows mr-three's layout documents where they overlap (`places`
  with their `screens`, `decorations` with a `source`,
  [§8.1](../../runtime/components/addon/mr-three/plan/design-technical.md#81-layout-documents)), so sharing world
  data later stays possible.

### 6.3 Live data in the world

A readout (a count, a level, a status) calls a service over REST as the signed-in user, at a modest rate, and shows
nothing it is refused. The same rule as mr-three's world-state services
([§10.1](../../runtime/components/addon/mr-three/plan/design-technical.md#101-world-state-services)): counts that
mirror a list in the app and are checked against it. The HUD's notification counts need no page: the game holds
`/notws` itself through `moqui-client`'s `socket`.

### 6.4 Later: presence and sound

Other people in the world need a socket of their own (mr-three's N1: a component's socket family with a bounded queue
that drops old frames,
[§20](../../runtime/components/addon/mr-three/plan/design-technical.md#20-framework-and-data-needs)) and the zone rules
of mr-three's [§13](../../runtime/components/addon/mr-three/plan/design-technical.md#13-presence). On the client that
is a new family in `moqui-client`'s `socket`, which holds `/notws`, `/callws` and `/termws` today. Sound in the world
is the native audio client already in [Future-Plans](../Future-Plans.md#desktop-and-mobile-apps) (str0m, Opus,
`sframe`), placed in 3D.

## 7. AR and XR

| Target | Path | Status |
| --- | --- | --- |
| Android phone AR | ARCore's C API through the NDK: the device pose as the camera, planes and anchors, and the camera image behind the scene | Our own binding; no maintained Rust binding or Bevy plugin exists. The alternative is ARCore for Jetpack XR, Google's one library for phones and headsets (Kotlin, 1.0.0 of October 21, 2026), called through JNI (*unverified*) |
| iPhone AR | ARKit through `objc2` (`objc2-ar-kit` has the raw bindings): the same pieces | Our own binding, after iOS itself |
| Headsets on OpenXR (Quest, PC VR, Android XR) | `bevy_mod_openxr`, a community crate | Its 0.6.0 is for Bevy 0.19, and its port to Bevy 0.20 is unmerged eight weeks after 0.20; earlier it followed Bevy within a month. Its authors test Quest and SteamVR; Android XR is untried. The headset phase pins Bevy to what this crate supports, or carries the port |
| Apple Vision Pro | Compositor Services | Not planned; nothing joins Bevy or wgpu to it |

No OpenXR runtime does AR on a phone held in the hand, so phones and headsets are two paths whichever binding is
chosen.

- **The camera image is the hard part of phone AR** (*unverified, hard*). ARCore hands it as an OpenGL external
  texture or an Android hardware buffer, and wgpu imports neither today (its texture-import issue is open; a hardware
  buffer's formats and samplers are the blocker). G2 tries two ways round: the camera's CPU image uploaded each frame,
  and the camera drawn by a native view under a transparent game surface.
- **Anchoring data to things** is the business half: a marker on a shelf, a machine or a box; a facility location's
  position (mr-three's N8, Mantle's); a geographic position for outdoor work. Neither ARCore nor ARKit tracks a QR
  code: both track printed images of a known size, and ARCore's guide says codes do poorly as such images. A QR code
  is therefore read by our own detection on the camera image and placed by a hit test, or the label carries an image
  target beside its code. What is overlaid comes from services as in [§6.3](#63-live-data-in-the-world).
- **Pages in AR and XR are panels in space** ([§5.1](#51-two-ways-to-show-a-page)): CEF's texture where CEF runs,
  which is why the desktop path renders off-screen from the start, and a compositor layer on standalone headsets.

## 8. Platforms and building

- **Order:** Linux desktop (the development machines), then Android and AR on it, then macOS and Windows; iOS and
  headsets after.
- **Building:** plain Cargo in the repository's `app/`, not `./moq`. Bevy pinned exactly (`=`), upgraded in its own
  commit with the shader checks and the image goldens run. CEF downloaded and pinned by hash as moqui-desktop does it.
  Android as Bevy documents it: cargo-ndk and a Gradle project around a GameActivity.
- **Bevy's releases are a standing cost.** Bevy 0.20.1 is current. Its 2026 releases came on January 13, June 19 and
  October 8, so the next is likely during G0 or G1, and each one moves `bevy_cef` and, later, the OpenXR crate with
  it. [§11](#11-what-nvforever-shows) has what one upgrade cost NVForever.
- **Build profile:** the app at `opt-level = 1` and its dependencies at 3 in development, which keeps a one-line
  edit's rebuild to seconds.
- **Size:** tens of MB for the binary and CEF beside it, a second copy beside the desktop app's. CEF's size on disk is
  measured in G0; the desktop app's bundle is the reference.
- **Patches:** any patched crate is vendored with a note of what changed, why, and when it can be dropped, and is
  dropped when upstream has it.

## 9. Testing

In mr-moqui's terms ([Build-Test](../../docs/Build-Test.md#the-two-suites)): the root crates' tests and the shader
checks are regression tests, run while working; the browser test, the goldens and the benchmark are acceptance tests,
run when asked.

- **Root crates:** ordinary `cargo test`, no GPU.
- **Shaders:** WGSL compiled by naga on the CPU in `cargo test`, for any shader of our own.
- **The component (from G3):** its specs in `test/` and `test/acceptance/` as any component's. Nothing that
  `./moq test-apps` runs compiles Bevy or CEF.
- **Rendering:** a headless wgpu render of a test scene compared with a golden image by a similarity score (SSIM) with
  masks, on machines with a GPU. On CI without one, a software Vulkan driver may serve (*unverified*); NVForever
  renders nothing in CI. A golden, a tolerance or the comparator is never edited to make a test pass.
- **The browser in the game:** a test against a running development server opens a terminal, checks the page loaded
  signed in, sends a click and a key, and closes it. This is the slowest test.
- **A mode an agent can drive:** from the command line, fly a scripted route, open a terminal, and write a
  screenshot, so a session checks its own change by looking. Bevy's remote protocol (`bevy_remote`) may serve for
  reading state and sending input (*unverified*).
- **Speed:** a benchmark mode that flies a fixed route through a scene per quality tier and records frame times, idle
  CPU and memory, compared across builds.

## 10. Dependencies and licences

| Crate | Use | Licence |
| --- | --- | --- |
| `bevy` | Engine | MIT OR Apache-2.0 |
| `wgpu`, `naga` | Through Bevy; naga for the shader checks | MIT OR Apache-2.0 |
| `bevy_cef` | CEF in Bevy, if G0a keeps it ([§5.2](#52-desktop-cef-windowless)) | Apache-2.0 OR MIT |
| `cef` (and the CEF binaries) | Desktop browser | Apache-2.0 OR MIT for the crate; CEF BSD-3-Clause, Chromium's own notices, shipped as a notices file in the bundle |
| `keyring-core` and a store per OS | The device key in the OS key store, as moqui-desktop | As in moqui-desktop's `Cargo.toml` |
| A physics crate | None until a scene needs one; a walk grid is `game-nav`'s | `rapier3d` Apache-2.0, `avian3d` MIT OR Apache-2.0; both follow Bevy 0.20 |
| `bevy_mod_openxr` | Headsets, later | MIT OR Apache-2.0 |
| `objc2-ar-kit` | iPhone AR, later | Zlib OR Apache-2.0 OR MIT |
| ARCore | Android AR | Google's SDK terms, *unverified* |
| `servo` | Only if the probe says so ([§5.8](#58-servo-a-wildcard)) | MPL-2.0 |
| `moqui-client`, `moqui-lib` | Accounts, sign-in, proxy | This repository's |

Licences are confirmed and versions pinned when each is added, with `cargo-deny` as in mr-moqui. The repository is
CC0 1.0 with the Grant of Patent License ([§13](#13-decisions)).

## 11. What NVForever shows

[NVForever](https://github.com/LootJunkieAzza/NVForever), a clean-room Fallout: New Vegas engine on Bevy 0.20.1, is
evidence that Bevy holds up in a large, agent-built application. It releases and tests on Windows and Linux; macOS
(Metal) is a source build with no CI, and Android is experimental, with resume after the surface is lost, the soft
keyboard and accessibility not yet qualified. It is **GPL-3.0-or-later**, so none of its code, including its patches
to Bevy crates, is copied into mr-game. What it teaches is taken as ideas, and mr-game is written from this section,
not with its source open beside the work. It was read at its commit `b8dd9055c`.

- Bevy in a workspace of its own (`engine/`), the other crates never compiling it, because a cold Bevy build takes
  several minutes (its `docs/adr/0001-bevy-viewer.md`; one workspace with a feature flag was rejected).
- Simulation state in plain ordered maps, not an ECS, mirrored into entities by the app (`fnv-sim`).
- An exact pin, upgraded in its own commit with a full check run. Its one upgrade so far, 0.19 to 0.20, came 23 days
  after it pinned 0.19: the version, 53 shader files ported from WGSL to WESL, API fixes, and its own pointer state
  in place of the `Interaction` and `Button` that Bevy 0.20 deprecated.
- **Fourteen patched crates**, from one a month earlier, with a 1,743-line record of the reasons: eight Bevy crates,
  wgpu-hal, naga, winit, gpu-allocator, gilrs and rapier3d. Two are for Android (cursor grab, controller input),
  three for Windows, one for macOS's Metal defaults, none for Linux; the rest serve renderer features and speed that
  mr-game does not need. The kinds that would reach mr-game are the Android and macOS ones.
- A screen drawn into an image and shown on a mesh, with the window's pointer cast onto the surface and turned into
  screen coordinates: mr-game's page on a surface, already working on Bevy.
- Menus in Bevy's UI with its own controls, and no IME composition handling: the reason mr-game's forms are web pages.
- Unused Bevy plugins switched off, because they add systems that run every frame.
- Shader checks on the CPU with naga (`engine/nvf-shader-tests`), and wgpu's `noop` device for a few layout tests.
  Its CI has no GPU and renders nothing.
- An image comparator with SSIM, colour error, masks and tiles (its parity lab, a Python tool run locally), under the
  rule that no golden, tolerance or comparator is edited to pass.
- A benchmark mode: scripted camera routes per quality preset, frame-time graphs.
- A dependency document and a `cargo-deny` licence list (`docs/design/dependencies.md`, `deny.toml`).
- A development profile with the app at `opt-level = 1` and dependencies at 3: a one-line edit then rebuilds in 10 to
  20 seconds. Its CI build of the engine takes about 23 minutes.
- A new process in place of tearing a world down: two GPU devices alive at once lost both on a 4 GB card. That is a
  way to switch worlds or accounts, and a caution for CEF's GPU process on the same card.
- A log per run, a crash report per panic with paths redacted, and a clean-exit marker that shows a silent death.
- Android on a NativeActivity with the NDK's compiler, minimum SDK 29, arm64 and Vulkan 1.1 only, and about 4,000
  lines of Java around it. mr-game takes GameActivity instead ([§5.7](#57-mobile)), so this is not its model.

Most of its size is Fallout's formats and rules, its gameplay and menus, and a large renderer's extras (FSR, DLSS, HDR
output); none of that is needed here. mr-game's art is glTF, which stock Bevy loads.

## 12. Phases

| Phase | Deliverable | Done when |
| --- | --- | --- |
| G0a The browser in the game (Linux) | A room in glTF with one terminal; sign-in through `moqui-client` from the console; the terminal opens a real screen through `bevy_cef` as a window over the game and on the terminal's mesh, loaded through the game's scheme with the key; the bridge's socket ([§5.4](#54-the-page-bridge)); keys, IME and a `<select>`; Chromium's sandbox on | A screen is used from the game end to end and receives a push; and it is written down whether mr-game depends on `bevy_cef`, forks it or writes its own |
| G0b Measurements | Reactive drawing; the same room in three.js on WebGL2 in the desktop app's Chromium; the pass values set before measuring ([§14](#14-open-for-the-owners-decision)) | Idle CPU, memory with no page, one page and three pages live, input latency, CEF's start time and frame times are recorded for both, against the pass values |
| Servo probe | The qvt shell and one screen in Servo, time-boxed, beside G0 and blocking nothing | The result is written down |
| G1 Android | The same room on a phone as a GameActivity, the WebView over the game, its scheme and bridge with request bodies and sockets, the key in the Android Keystore | The terminal's screen is used on a phone, across a pause and resume and with the soft keyboard; battery and memory recorded |
| G2 AR probe | ARCore on Android: the pose, the camera image by one of the two ways of [§7](#7-ar-and-xr), one readout anchored to a QR code or an image target, its terminal's screen opened from it | A readout stays on its marker while the phone moves, and opens its screen |
| G3 A first world | mr-game's component on the server: the world and terminal data, which terminals open for a user, the screen-only shell mode ([§6.1](#61-a-screen-without-the-shell)); the scene and terminal documents fetched and validated; several terminals and readouts on live data; the HUD and a sign-in form; quality tiers; an update path | A world configured on the server opens the right screen at each terminal for each user, and readouts match the apps' lists |
| G4 macOS, Windows | The desktop path on the other two, CEF pinned for each, the macOS helper bundles | The G0 checks pass on both |
| Later | Presence and sound ([§6.4](#64-later-presence-and-sound)), iOS, headsets on OpenXR, gameplay, mr-three's town drawn natively, a browser version if asked for | Each its own design |

G0 is the decision point: if the browser in the game (G0a), or the efficiency gain (G0b), does not hold up, the plan
is revisited before anything else is built. G0a comes first because it carries the most risk and decides the most.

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

## 14. Open, for the owner's decision

Recommended by the second pass and not decided:

| # | Question | Recommended |
| --- | --- | --- |
| 1 | `bevy_cef`: depend on it, fork it, or write our own from the three sources of [§5.2](#52-desktop-cef-windowless) | Start G0a on it and decide from what G0a finds. It is a small project, so a fork is the likely end |
| 2 | Where the repository is checked out | `runtime/components/addon/mr-game` ([§4.1](#41-the-repository-and-its-workspaces)), since G3 makes it a component |
| 3 | The scheme's logic that needs no Tauri (`moqui-client-tauri` `scheme.rs`: the forwarding, a 401's check, a document's handling) moved down into `moqui-client`, so three hosts share it and the game does not write a third copy | Yes, after G0a shows what the game needs of it. It touches the desktop and mobile glue, which [§1](#1-summary) says the game changes neither |
| 4 | Which of the screens of [§5.5](#55-screens-that-do-not-open-in-a-terminal) the game takes on | None before G3 |
| 5 | Android's requests: the scheme and bridge, or a header added by the WebView ([§5.7](#57-mobile)) | The scheme and bridge, as moqui-mobile; try the header in G1 only if the bridge costs more than expected |
| 6 | The AR binding: ARCore's C API, or ARCore for Jetpack XR through JNI ([§7](#7-ar-and-xr)) | Decide in G2 from which gives the camera image |
| 7 | The pass values of G0b | Set them before G0b starts, each against a desktop app window showing the same screen |

**Risks, largest first**

| Risk | Where it shows |
| --- | --- |
| Input in the embedded browser (IME, popups, focus, key translation) is not good enough to work in | G0a |
| The page bridge and scheme are a third copy of glue that the other two apps keep changing | G0a, item 3 |
| Bevy's releases: each moves the pin, `bevy_cef`, later the OpenXR crate, and any patch | Every phase |
| Android's WebView over the game: focus, the soft keyboard, bodies | G1 |
| The camera image into wgpu | G2 |
| Pages in standalone headsets | After G4 |
