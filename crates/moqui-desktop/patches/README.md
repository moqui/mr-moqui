# Patched crates of the desktop app

`[patch.crates-io]` in `../Cargo.toml` replaces these crates for the desktop app only (its own workspace). Each is the
crate's published source, less its tests, with the changes below marked `MR Moqui patch` in the code.

## tauri-runtime-cef 3.0.0-alpha.7

On macOS every webview is CEF's Alloy style, which has no screen picker and refuses desktop capture
(docs/ui/Desktop-Client.md "Screen share"). The app shows its own list of displays and windows (`src/capture.rs`), and
the page asks for the one picked by its desktop media id (`getUserMedia` with `chromeMediaSource: "desktop"`).

- `src/cef_impl/client/permission.rs`: `grant_next_desktop_capture(within)` arms one grant; the next media access
  request for desktop capture alone (no camera or microphone with it) within that time, which the application's
  handler answers `Allow`, is granted. Any other desktop request keeps the published behavior: Chromium's picker under
  Chrome style, refused under Alloy style.
- `src/lib.rs`, `src/cef_impl/client/mod.rs`: the function exported.

Offline Maps reads a packaged PMTiles archive by ranges through the app's protocol handler, which answers each with the
slice alone (206). CEF then asks the resource handler to skip to the range's start, which the published handler refused,
and for an open-ended range it was told no length.

- `src/cef_impl/request_handler.rs`: `skip` acknowledges the offset the response's `Content-Range` starts at (any other
  fails, as CEF's contract asks), and a 206 response gives its `Content-Length` as the response length.

Web tabs show content nobody chose to trust ([Autofill-Tools §3.2](../../../plans/Autofill-Tools.md#32-isolation-of-a-web-tab),
SEC-CLI-131). The published runtime gives every webview Tauri's initialization scripts (the invoke key among them),
an IPC handler, `window.ipc` in every V8 context of every frame, the app's URI schemes and the drag-drop bridge.

- `src/webview.rs`, `src/tauri_ext.rs`: `WebviewBuilderCefExt::web_content()` marks a webview as web content: its
  initialization scripts, URI scheme handlers, IPC handler and drag-drop bridge are dropped before its browser is made,
  and the browser's `extra_info` says so (`mr-moqui:web-content`). `request_filter(f)` puts every request of the
  webview's frames past `f` first.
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
