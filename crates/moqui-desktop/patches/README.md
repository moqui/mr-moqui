# Patched crates of the desktop app

`[patch.crates-io]` in `../Cargo.toml` replaces these crates for the desktop app only (its own workspace). Each is the
crate's published source, less its tests, with the changes below marked `MR Moqui patch` in the code.

## download-cef 3.0.1

The build script of `cef-dll-sys` gets the CEF distribution with it. The published crate takes the one CEF build the `cef`
crate names, and only as `.tar.bz2`; Chromium's security fixes come as newer builds of the same line, which no release of
the crate may name, and which are `.tar.xz` since 156.0.34.

- `src/lib.rs`: `NEWER_BUILDS`, the build to take for the one the crate names (156.0.35, Chromium 156.0.8078.149, for
  156.0.30), and `.tar.xz` archives. `Cargo.toml`: `liblzma` for them. The tests are left out.

For a newer build of the line: check in the CEF index (<https://cef-builds.spotifycdn.com/index.html>) that it is of the
stable channel, compare `CEF_API_HASH_*` of the two builds' `include/cef_api_versions.h`, change `NEWER_BUILDS`, put the
archives' SHA-256 in `../cef-archives.sha256`, and run `./moq desktop build`. A new milestone needs a release of the
`cef` crate and of tauri-runtime-cef.

## tauri-runtime-cef 3.0.0-alpha.8

The version the app and the profile's `Last Version` file give is that of the distribution built against, not the `cef`
crate's constant (`build.rs`, `src/downgrade.rs`, `src/lib.rs` `chromium_version`).

`sandbox_enabled` reports the sandbox setting and command line after CEF starts. The app uses it to decide whether
to offer web tabs. On Linux the runtime checks whether this AppImage can use a user namespace, including when it
has an AppArmor exception. On Windows the runtime lacks a sandbox broker.

On Linux under X11 (seen with KDE's KWin), GTK can leave the keyboard focus on its one-pixel focus proxy when a window
opens or is activated again, so what the person types reaches no page (the installed AppImage on KDE X11,
plans/Mobile-Desktop-Exit-Checks.md). The mapped browser view of the window that had the keyboard last takes the focus
from that proxy or from the toplevel; any other focus (another window, a GTK control, a view that has it) is left alone.
Between two views of a window, Chromium activates its own by asking the window manager, which leaves a child window
alone: the page believed it had the keyboard, and what the person typed went to the tab they had left.

- `src/platform/linux/window.rs`: `AppWindow::focus_browser_from_proxy`.
- `src/runtime.rs` (a window's `Focused(true)`) and `src/webview.rs` (a browser added to a window): its calls.
- `src/cef_impl/client/focus.rs` (new), `src/webview.rs`: `AppWebview::focus_turn`, when a view last had the keyboard.
- `src/platform/linux/webview.rs`: `AppWebview::take_keyboard`, called by the webview's `set_focus`, moves X11's focus
  to the view, only from within the same toplevel, so never from another application.

On Linux the event loop never slept and took a whole CPU (CEF 156, 2026-12-19). With CEF's external message pump nothing
runs Chromium's own GLib pump, whose work source then asks GLib for a wait of 0 at every pass and has nothing to dispatch.

- `src/external_message_pump/linux.rs`: `remove_idle_chromium_source`, for the sources `cef::initialize` added, and only
  one that does just that.
- `src/runtime.rs`: its call after `cef::initialize`.

On macOS every webview is CEF's Alloy style, which has no screen picker and refuses desktop capture
(docs/ui/Desktop-Client.md "Screen share"). The app shows its own list of displays and windows (`src/capture.rs`), and
the page asks for the one picked by its desktop media id (`getUserMedia` with `chromeMediaSource: "desktop"`).

- `src/cef_impl/client/permission.rs`: `grant_next_desktop_capture(within)` arms one grant; the next media access
  request for desktop capture alone (no camera or microphone with it) within that time, which the application's
  handler answers `Allow`, is granted. Any other desktop request keeps the published behavior: Chromium's picker under
  Chrome style, refused under Alloy style.
- `src/lib.rs`, `src/cef_impl/client/mod.rs`: the function exported.

The application decides a page's camera, microphone and screen capture by the page's origin. Tauri's permission
callback gives it the webview and the kind alone, and the webview's URL getter blocks until the event loop answers: CEF
calls the permission handler on the UI thread from its message pump, outside any winit callback, so the getter waited
on the loop that thread runs and the app froze at a call's first `getUserMedia` (macOS, 2026-12-10).

- `src/cef_impl/client/permission.rs`: `requesting_origin()` is the origin CEF gave for the request the application's
  handler is deciding, held on that thread while it decides (media access and the other permission prompts), `None`
  outside it.
- `src/lib.rs`, `src/cef_impl/client/mod.rs`: the function exported.

On macOS Chromium captures in its sandboxed audio and video services, whose own access request does not reach the
user's permission daemon (`tccd`), so macOS may never ask the person and the microphone gives only silence. Chrome asks
from its browser process before it captures; so does the app now.

- `src/cef_impl/client/media_access.rs` (new, macOS): `ask(audio, video, done)` asks AVFoundation
  (`authorizationStatusForMediaType`, and `requestAccessForMediaType` where the person has not answered: its prompt),
  `done` getting the answers at once or when the person answered, never blocking the UI thread.
- `src/cef_impl/client/permission.rs`, `src/web_hooks.rs`: `grant_media` answers a page's grant of the camera and
  microphone (the application's `Allow`, Alloy style's blanket grant, a web tab's ask allowed) with what macOS grants
  the app too, the device it refuses left out; elsewhere it grants at once.
- `Cargo.toml`: `block2` (already in the tree) for the answer's block.

Offline Maps reads a packaged PMTiles archive by ranges through the app's protocol handler, which answers each with the
slice alone (206). CEF then asks the resource handler to skip to the range's start, which the published handler refused,
and for an open-ended range it was told no length.

- `src/cef_impl/request_handler.rs`: `skip` acknowledges the offset the response's `Content-Range` starts at (any other
  fails, as CEF's contract asks), and a 206 response gives its `Content-Length` as the response length.

A page may send a header the `http` crate does not take, or an address over its longest; the app goes on with either.

- `src/cef_impl/request_handler.rs`: `append_header` keeps a header's bytes as CEF gives them and leaves out one that is none, and a
  request whose address is not taken is answered 414.

A page may use the native vault only from a window whose own document is a vault screen's
(`moqui_client_tauri::vault`). Chromium sends a custom scheme no `Sec-Fetch-Dest`, so the app's protocol handler could not
tell that document's request from a frame's.

- `src/cef_impl/request_handler.rs`: `process_request` marks the request of a window's main-frame document
  (`x-moqui-main-frame`, from the request's resource type) and takes off a copy a page sent. The wry patch of the phone
  app sets the same mark.

Web tabs show content nobody chose to trust ([Autofill-Tools §3.2](../../../plans/archive/Autofill-Tools.md#32-isolation-of-a-web-tab),
SEC-CLI-131). The published runtime gives every webview Tauri's initialization scripts (the invoke key among them),
an IPC handler, `window.ipc` in every V8 context of every frame, the app's URI schemes and the drag-drop bridge.

- `src/webview.rs`, `src/tauri_ext.rs`: `WebviewBuilderCefExt::web_content()` marks a webview as web content: its
  initialization scripts, URI scheme handlers, IPC handler and drag-drop bridge are dropped before its browser is made,
  and the browser's `extra_info` says so (`mr-moqui:web-content`). `request_filter(f)` puts every request of the
  webview's frames past `f` first, by its address as it is written, and with `src/cef_impl/request_context.rs` those of
  its profile that no browser makes (a service worker's).
- `src/cef_impl/web_content.rs` (new), `src/cef_impl/ipc.rs`: the render process keeps the browsers whose `extra_info`
  says web content and installs no `window.ipc` in their contexts (the top document, its frames, isolated worlds). The
  browser process drops their IPC messages anyway, as their client has no IPC handler. That render process is the app's
  own binary on Linux and Windows. On macOS it is the helper apps' executable, which the Tauri bundler compiles from
  source of its own; `../cef-helper` is that source with the same handler, compiling `web_content.rs` as a module, and
  the bundle step builds it in the bundler's place (`scripts/cef-helper-cargo.sh`, SEC-CLI-132).
- `src/cef_impl/client/mod.rs`, `src/cef_impl/request_handler.rs`: a web content browser and its popups cancel a
  request whose certificate does not validate, whatever the runtime's policy, and keep the request filter, run in a
  resource request handler before the drag-drop bridge's.
- `src/lib.rs`: `chromium_version()`, the Chromium of the CEF build, which the chrome shows.

The chrome answers what a web tab's page or server asks of the user, and takes its own keys before the page
([Autofill-Tools §3.1, §3.6](../../../plans/archive/Autofill-Tools.md#31-web-tabs-in-the-desktop-app)). The published
runtime gives the application no key hook, no find results, a permission handler that is told no origin and must
answer at once, and no HTTP authentication callback.

- `src/web_hooks.rs` (new), `src/tauri_ext.rs`, `src/webview.rs`: `WebviewBuilderCefExt::web_hooks(WebContentHooks)`
  for a webview and its popups: `key` (a key before the page, `true` takes it), `find_result`, `permission` (a
  `WebPermissionAsk` with the requesting origin and kinds, answered `allow(remember)` or `refuse()` now or later; dropped
  unanswered it is refused) and `auth` (a `WebAuthAsk` with the origin, realm, scheme and whether a proxy asks,
  answered `answer(user, password)` or `cancel()`; dropped, cancelled). `Webview::find`, `stop_finding` and
  `reset_permissions` (a grant's content settings back to ask, on the UI thread `with_webview` runs on), and
  `content_settings_of`.
- `src/cef_impl/client/keyboard.rs`: `on_pre_key_event` asks the key hook first.
- `src/cef_impl/client/find.rs` (new), `src/cef_impl/client/mod.rs`: a `FindHandler` to the find hook.
- `src/cef_impl/client/permission.rs`: with a permission hook, both entry points hand it the ask with the origin, and
  desktop capture is refused to web content. On the prompt path an allow is `ACCEPT` and a refusal `DENY` (the page
  hears it at once; `DISMISS` can leave its request unanswered), both of which Chromium stores for the origin, so the
  application takes them back with `reset_permissions` when the user forgets the answer.
- `src/cef_impl/request_handler.rs`: `auth_credentials` hands the auth hook the ask; with none it cancels, as
  published.

The application's own pages are tabs and windows too. The published runtime swallows Chromium's commands for them without
a word to the application, Chromium takes Ctrl+N, Ctrl+T and Ctrl+W before the page (so a terminal in it lost its
Ctrl+W), and Tauri forgets a webview at `close()` even when its page has the person stay.

- `src/web_hooks.rs`, `src/tauri_ext.rs`: `web_hooks` for a window's own webview as well, and two hooks more, of the
  webview alone: `key_left` (a key the page left alone, `true` takes it) and `closed` (its browser has really closed).
- `src/cef_impl/client/keyboard.rs`: with a `key_left` hook the three keys go to the page first; `on_key_event` asks the
  hook.
- `src/cef_impl/client/command.rs`: Chromium's own close of a tab or window is blocked as its other tab commands are.
- `src/cef_impl/request_handler.rs`: `on_open_urlfrom_tab` asks the handler of new windows about a link opened with
  Ctrl, Shift or the middle button; unhandled, Chromium put the new page in the browser's own place.
- `src/cef_impl/client/life_span.rs`: the `closed` hook. `src/webview.rs`: `Webview::try_close()`, which asks the page,
  and `close_now()`, which does not (an account signed out): `src/cef_impl/client/unload.rs` (new) answers the dialog that
  a forced close still showed on Linux.

A web tab opens a new window, or hands a `mailto:` or `tel:` link to the app, by what the person did in the page. CEF says
whether a navigation or a new window comes of a gesture; Tauri's handlers of both are told the address alone.

- `src/web_hooks.rs`: `by_user_gesture()` is CEF's word for the navigation or new window the application's handler is
  deciding, held on that thread while it decides, `false` outside it.
- `src/cef_impl/request_handler.rs` (`on_before_browse`), `src/cef_impl/client/life_span.rs` (`on_before_popup`): both
  handlers run within it.

On Linux the runtime is on X11 (XWayland under a Wayland session), where GDK scales by a whole number only, so on a
desktop at 125% the published runtime's scale factor was GDK's 1 while Chromium's device scale was 1.25 (it folds the
font DPI, `Xft.dpi` as GTK reads it into `gtk-xft-dpi`, into its scale on X11). A window asked for 1280 logical pixels
was 1280 physical, 1024 CSS pixels, and every child webview's bounds were short by the same factor. With the patch a
logical pixel is a CSS pixel at zoom 100%, as on macOS and Windows.

- `src/platform/linux/scale.rs` (new): the runtime's scale is Chromium's formula on the same GTK settings in the same
  process, the first monitor's GDK scale times `gtk-xft-dpi / 1024 / 96` rounded to 1/64, and Chromium is given it
  as `--force-device-scale-factor`, so the two cannot part. A `--force-device-scale-factor` the application passes
  (or, where Chromium takes the process's switches, the command line) is taken as the runtime's scale instead. Read
  once at start: a change of the desktop's scale while the app runs takes effect at its next start.
- `src/runtime.rs`: the scale read once GTK is up and before CEF starts; `ScaleFactorChanged` carries it.
- `src/platform/mod.rs`, `src/window.rs`, `src/webview.rs`: the window's and the monitors' `scale_factor()`, and the
  child webviews' bounds, use it (`window_scale_factor`, `monitor_scale_factor`); logical sizes and positions are made
  physical with it before winit, which would convert them with GDK's scale (window creation, size, position, min and
  max size, cursor position). The X11 host of the CEF children keeps GDK's scale, which is what converts GTK's widget
  geometry to X11 pixels.
- `src/platform/linux/webview.rs`: Chromium takes an X11 window's DIP size as the rectangle enclosing its
  root-relative pixel bounds divided by the scale, so a view whose root position is off the scale's grid (at 1.25 a
  coordinate that is not a multiple of 5) was a DIP longer, and its page two (a 95 pixel chrome strip showed 78 CSS
  pixels). Each view is sized from its root position to the length that comes out as it would on the grid
  (`scale::chromium_window_length`), never longer than asked; at a scale of 1 or less nothing changes and the two
  round trips for the root position are skipped. `bounds()` answers the bounds asked for, which a move or a reparent
  feeds back. Chromium sizes a view again only when it is resized, so a window moved later keeps what it was given;
  the views are sized once more at the toplevel's first move (`src/runtime.rs`), once a reparenting window manager
  has framed it.
- `src/runtime.rs`, `src/switches.rs`: an application switch written `--name=value` is appended as the switch `name`
  with its value, as Chromium reads it from a command line, not a switch named `name=value`, and the warnings about
  dangerous and replacing switches see it as `name`.
