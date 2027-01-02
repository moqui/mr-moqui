# Patched crates of the mobile app

`[patch.crates-io]` in `../Cargo.toml` replaces these crates for the mobile app only (its own workspace). Each is the
crate's published source, less its examples, with the changes below marked `MR Moqui patch` in the code. Kotlin files
are written into `gen/android/app/src/main/java/.../generated` by the crate's build script on each build, so a patch
there survives `cargo tauri android init`.

## wry 0.58.2

The app restricts wry's initialization scripts and IPC to its own origins (docs/ui/Mobile-Client.md "One webview").
Only the main frame can invoke the app's commands.

- `src/android/kotlin/RustWebView.kt`: the initialization scripts (`addDocumentStartJavaScript`) run in the app's own
  origins only (`PAGE_ORIGINS`: `http://moqui-shell.localhost`, `http://moqui-app.localhost`), not `*`.
- `src/android/kotlin/Ipc.kt` and `src/android/main_pipe.rs`: the IPC is a web message listener
  (`WebViewCompat.addWebMessageListener`) for those origins that drops a message from any frame but the main one,
  retaining wry's origin check on the request URL and dispatch off the UI thread. A WebView without web message
  listeners gets no IPC. The patch omits wry's `addJavascriptInterface` fallback, which every frame would get.
- `src/android/kotlin/RustWebViewClient.kt`: a frame's own navigation is not handed to the app's navigation handler,
  which decides the main frame's. The renderer gone (`onRenderProcessGone`) makes the activity again with a new WebView
  rather than ending the app's process (a second within a minute ends the activity), after `WryActivity.onRendererGone`,
  where the app leaves the page's calls (`CallManager.rendererGone`). `onPageCommitVisible` of the page that started
  last reaches the activity (`WryActivity.onPageVisible`), where the screenshots the page before blocked are let go
  (`ScreenSecurity.pageVisible`).
- `src/android/kotlin/proguard-wry.pro`: keeps `Ipc.attach`, which Rust calls.
- `src/android/kotlin/RustWebView.kt`: `javaScriptCanOpenWindowsAutomatically` is off (wry turns it on), so a page
  opens no window, and so sends the phone nowhere, without the user's gesture.
- `src/android/kotlin/RustWebView.kt` and `RustWebChromeClient.kt`: the view, and the page's alert, confirm and prompt
  dialogs once shown, drop a touch that came through another app's window (`filterTouchesWhenObscured`, through
  `RustWebView.refuseObscuredTouches`), the overlay defence Android has itself only from 12 (SEC-CLI-116); the app's
  activities and dialogs do the same (`ObscuredTouches.kt`).
- `src/android/kotlin/RustWebChromeClient.kt`: a page's alert, confirm and prompt dialogs have a title that names who
  asks (the shell's the app's name; the server pages', which share one origin, the server's host that Rust sets with
  `pageServer` as it opens them; another origin's, a frame's, its own host), and a prompt on the app's own origins is
  refused, so a page of one account's server cannot ask as the app for another account's password (SEC-CLI-119).
  `pageServer` is called by the app's Rust (`src/android.rs`), so its keep rule is in the app's `proguard-rules.pro`.
- `src/android/kotlin/RustWebChromeClient.kt`: a camera capture from a page's file input, photo or video, is written
  to `captures/` in the app's cache (`createCaptureFile`), a path of the FileProvider's (`res/xml/file_paths.xml`), not
  to the external files folder or, for a video, where the camera app puts it; the video takes `EXTRA_OUTPUT` and no
  longer fails on a camera that returns no data. A cancelled capture's file goes at once; one handed to the page stays
  until the next webview's chrome client starts, which empties the folder, since the WebView reads it only when the
  page reads or uploads it (SEC-CLI-89, SEC-CLI-110).
- `src/android/kotlin/RustWebChromeClient.kt` and `WryActivity.kt`: a file another app answers a page's file field with
  (the picker's, or a camera app's own in place of the capture file) goes to the page only when the app says so
  (`takesPicked`, `MainActivity.kt`), since the WebView reads it with the app's rights; the app's own capture file goes
  as it is. The app takes what it takes from a share (`ShareRules.refused`), and from Android's picker a work
  profile's file too; it is told once (`pickedRefused`) when some of a pick were left out.
- `src/android/binding.rs`: an answer's `Content-Type` that is no text is an empty one, as its other headers are.
- `src/android/kotlin/RustWebChromeClient.kt`: the camera, the microphone and the location go to the app's own origins
  only (`isPageOrigin`), so a frame of another origin in a server page is refused whatever the page delegates to it,
  and of the resources a page asks for only the camera and the microphone are granted, not protected media or MIDI
  (SEC-CLI-90).
- `src/android/binding.rs`: the main frame's own document request carries `x-moqui-main-frame` (from the WebView's
  `isForMainFrame`, the one place it tells), and a copy a request came with is dropped, so the app's scheme can tell
  the page's own document from what a frame of another origin in it starts (`src/scheme.rs` `page_site`,
  SEC-CLI-102).
- `src/android/kotlin/RustWebChromeClient.kt`: a page's fullscreen (a video's fullscreen button, or
  `requestFullscreen`) shows its view over the activity, in landscape, with the system bars hidden, until the page
  leaves it or Android's back does (`leaveFullscreen`). wry hid the view at once, so fullscreen never showed. The
  page asks for another orientation before it calls `requestFullscreen`, with
  `moquiDesktop.fullscreenOrientation("portrait" | "landscape" | "auto")` (src/commands.rs): `portrait` for a
  vertical video, `auto` for the orientation before. It holds until the fullscreen ends. A landscape fullscreen also
  ends when the phone is turned upright after it was seen in landscape. When a landscape fullscreen ends, the app is
  in portrait at once; it takes its own orientation again when the phone is upright (an OrientationEventListener).
- `src/android/kotlin/WryActivity.kt`: `keepWebViewRunning()` (false unless the app says so): while it is true the
  activity's pause does not pause the webview, so a page's audio and its timers go on in the background
  (`MediaPlayback.kt`, src/media.rs). `requestPermissions` is open, so the app knows while a page's question for the
  camera or the microphone is open, and answers one just refused itself (`MainActivity.kt`).
- `src/android/main_pipe.rs`: a `GetUrl` answer to a caller that stopped waiting is dropped. wry unwrapped the send,
  so a URL asked from the main thread (it times out, then the main thread answers) aborted the app.

These limits are Android's only: the app's own origins for the initialization scripts and the IPC, the main frame alone,
and who gets the camera, the microphone and the location. wry's iOS side (`src/wkwebview`) is as published, so they are
to be made there too before the app is built for iOS.

`./moq android dev` and `build` stop when `cargo tree -i wry` shows a wry that is not this copy (cargo builds a wry the
patch no longer matches from crates.io with only a warning), so a Tauri update cannot drop the patch unseen.

To move to a newer wry: copy its published source here (less `examples` and their `[[example]]` tables), apply the
same changes, and check that a cross-origin iframe still cannot invoke (scripts/android-smoke.sh).
