// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! MR Moqui patch: the application's hooks into a browser of web content (a web tab, plans/archive/Autofill-Tools.md §3.1 and
//! §3.6): a key before the page sees it, the results of a find in the page, a page's permission requests with the
//! origin that asks, answered now or later, and a server's request for HTTP authentication, answered from the
//! application's own UI; and, for the application's own pages too, a key the page left alone and the browser's end.
//! Each is set with `WebviewBuilderCefExt::web_hooks` and reaches only that webview and its popups (those last two, the
//! webview alone).
//!
//! An ask the application drops without answering is refused (a permission) or cancelled (an authentication), so CEF
//! is always answered.

use std::sync::{Arc, Mutex};

use cef::*;
use tauri_runtime::webview::PermissionKind;

std::thread_local! {
  static USER_GESTURE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the navigation or new window the application's handler is deciding now comes of a gesture of the user in the
/// page, as CEF says; called from that handler (`false` outside one).
pub fn by_user_gesture() -> bool {
  USER_GESTURE.with(std::cell::Cell::get)
}

/// `decide` with `gesture` held for [`by_user_gesture`] while the application's handler runs.
pub(crate) fn deciding_by<R>(gesture: bool, decide: impl FnOnce() -> R) -> R {
  let held = USER_GESTURE.with(|slot| slot.replace(gesture));
  let answer = decide();
  USER_GESTURE.with(|slot| slot.set(held));
  answer
}

#[cfg(test)]
mod gesture_tests {
  use super::{by_user_gesture, deciding_by};

  #[test]
  fn the_gesture_is_held_while_the_handler_decides_and_only_then() {
    assert!(!by_user_gesture());
    let seen = deciding_by(true, || (deciding_by(false, by_user_gesture), by_user_gesture()));
    assert_eq!(seen, (false, true));
    assert!(!by_user_gesture());
  }
}

#[cfg(test)]
mod key_tests {
  use super::WebKey;

  /// The keys Chromium takes before the page are Ctrl+N, T and W, with Shift or not; AltGr (Ctrl+Alt) types a letter.
  #[cfg(not(target_os = "macos"))]
  #[test]
  fn the_reserved_keys_are_the_window_and_tab_ones() {
    let key = |key_code: i32, control: bool, alt: bool, down: bool| WebKey {
      key_code,
      shift: false,
      control,
      alt,
      command: false,
      down,
    };
    for code in [78, 84, 87] {
      assert!(key(code, true, false, true).is_reserved());
      assert!(WebKey { shift: true, ..key(code, true, false, true) }.is_reserved());
      assert!(!key(code, false, false, true).is_reserved());
      assert!(!key(code, true, true, true).is_reserved());
      assert!(!key(code, true, false, false).is_reserved());
    }
    assert!(!key(70, true, false, true).is_reserved());
  }
}

/// A key of a web content browser, before its page sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WebKey {
  /// The Windows virtual key code (`F` is 70, Escape 27, F12 123), the same on every OS.
  pub key_code: i32,
  /// Shift.
  pub shift: bool,
  /// Control.
  pub control: bool,
  /// Alt (Option on macOS).
  pub alt: bool,
  /// Command on macOS.
  pub command: bool,
  /// A key press (not its release).
  pub down: bool,
}

impl WebKey {
  /// The platform's command modifier: Command on macOS, Control elsewhere.
  pub fn primary(&self) -> bool {
    if cfg!(target_os = "macos") {
      self.command
    } else {
      self.control
    }
  }

  /// Whether Chromium takes this key before the page: Ctrl+N, Ctrl+T, Ctrl+W, and with Shift (macOS's Alloy style has
  /// no such keys).
  pub(crate) fn is_reserved(&self) -> bool {
    cfg!(not(target_os = "macos")) && self.down && self.control && !self.alt && matches!(self.key_code, 78 | 84 | 87)
  }

  pub(crate) fn from_cef(event: &KeyEvent) -> WebKey {
    use cef::sys::{cef_event_flags_t, cef_key_event_type_t};
    #[cfg(windows)]
    let modifiers = event.modifiers as u32;
    #[cfg(not(windows))]
    let modifiers = event.modifiers;
    let flag = |bit: cef_event_flags_t| modifiers & (bit.0 as u32) != 0;
    let up: KeyEventType = cef_key_event_type_t::KEYEVENT_KEYUP.into();
    let char_event: KeyEventType = cef_key_event_type_t::KEYEVENT_CHAR.into();
    WebKey {
      key_code: event.windows_key_code,
      shift: flag(cef_event_flags_t::EVENTFLAG_SHIFT_DOWN),
      control: flag(cef_event_flags_t::EVENTFLAG_CONTROL_DOWN),
      alt: flag(cef_event_flags_t::EVENTFLAG_ALT_DOWN),
      command: flag(cef_event_flags_t::EVENTFLAG_COMMAND_DOWN),
      down: event.type_ != up && event.type_ != char_event,
    }
  }
}

/// A key's hook: `true` takes the key from the page.
pub type WebKeyHook = dyn Fn(&WebKey) -> bool + Send + Sync + 'static;

/// The result of a find in the page (`BrowserHost::find`), as Chromium reports it while it counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WebFindResult {
  /// The find's identifier.
  pub identifier: i32,
  /// The matches found so far.
  pub count: i32,
  /// The match selected, from 1.
  pub active: i32,
  /// The count is complete.
  pub final_update: bool,
}

/// A find's hook.
pub type WebFindHook = dyn Fn(WebFindResult) + Send + Sync + 'static;

/// How a permission request is to be answered.
enum Reply {
  /// The media path (camera, microphone): asked at every `getUserMedia`, nothing persisted by the answer.
  Media {
    callback: MediaAccessCallback,
    requested: u32,
    host: Option<BrowserHost>,
  },
  /// The prompt path (location, notifications, …): an `ACCEPT` is persisted by Chromium.
  Prompt(PermissionPromptCallback),
}

/// A page's permission request, with the origin that asks: answered by [`Self::allow`] or [`Self::refuse`], now or
/// later; dropped unanswered, it is refused.
pub struct WebPermissionAsk {
  /// The requesting origin, as Chromium names it.
  pub origin: String,
  /// What it asks for (camera and microphone may come together).
  pub kinds: Vec<PermissionKind>,
  /// From the media path: asked at every call. The prompt path is asked only while Chromium's setting says ask.
  pub media: bool,
  reply: Mutex<Option<Reply>>,
}

impl std::fmt::Debug for WebPermissionAsk {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter
      .debug_struct("WebPermissionAsk")
      .field("origin", &self.origin)
      .field("kinds", &self.kinds)
      .field("media", &self.media)
      .finish()
  }
}

impl WebPermissionAsk {
  pub(crate) fn media(origin: String, kinds: Vec<PermissionKind>, callback: MediaAccessCallback, requested: u32, host: Option<BrowserHost>) -> Self {
    WebPermissionAsk {
      origin,
      kinds,
      media: true,
      reply: Mutex::new(Some(Reply::Media { callback, requested, host })),
    }
  }

  pub(crate) fn prompt(origin: String, kinds: Vec<PermissionKind>, callback: PermissionPromptCallback) -> Self {
    WebPermissionAsk {
      origin,
      kinds,
      media: false,
      reply: Mutex::new(Some(Reply::Prompt(callback))),
    }
  }

  fn take(&self) -> Option<Reply> {
    self.reply.lock().ok().and_then(|mut reply| reply.take())
  }

  /// Grant it. `remember`: on the media path, the content setting is written too (as Chrome's prompt does), so the
  /// page sees its devices' names; the prompt path's grant is always persisted by Chromium, which the application
  /// takes back with `set_content_setting` when it meant it once.
  pub fn allow(&self, remember: bool) {
    match self.take() {
      Some(Reply::Media { callback, requested, host }) => {
        if remember {
          crate::cef_impl::client::allow_media_settings(host.as_ref(), &self.origin, requested);
        }
        // MR Moqui patch: only as macOS grants the devices to the app
        crate::cef_impl::client::grant_media(callback, requested);
      }
      Some(Reply::Prompt(callback)) => callback.cont(PermissionRequestResult::ACCEPT),
      None => {}
    }
  }

  /// Refuse it. The prompt path is answered `DENY`, which the page hears at once and Chromium stores as a block of
  /// the origin, so it is not asked again; the application takes that back (`Webview::reset_permissions`) when the
  /// user forgets the answer. (`DISMISS` would store nothing, but can leave a page's request unanswered.)
  pub fn refuse(&self) {
    match self.take() {
      Some(Reply::Media { callback, .. }) => callback.cont(0),
      Some(Reply::Prompt(callback)) => callback.cont(PermissionRequestResult::DENY),
      None => {}
    }
  }
}

impl Drop for WebPermissionAsk {
  fn drop(&mut self) {
    self.refuse();
  }
}

/// A permission request's hook. The ask is the application's to keep and answer later.
pub type WebPermissionHook = dyn Fn(Arc<WebPermissionAsk>) + Send + Sync + 'static;

/// A server's request for HTTP authentication (Basic, Digest, …) or a proxy's: answered by [`Self::answer`] or
/// [`Self::cancel`], now or later; dropped unanswered, it is cancelled.
pub struct WebAuthAsk {
  /// The origin of the request that was refused, `scheme://host[:port]`.
  pub origin: String,
  /// The host that asks (the proxy's for a proxy).
  pub host: String,
  pub port: i32,
  /// The realm the server names.
  pub realm: String,
  /// The scheme (`basic`, `digest`).
  pub scheme: String,
  /// A proxy asks, not the site.
  pub proxy: bool,
  callback: Mutex<Option<AuthCallback>>,
}

impl std::fmt::Debug for WebAuthAsk {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter
      .debug_struct("WebAuthAsk")
      .field("origin", &self.origin)
      .field("realm", &self.realm)
      .field("scheme", &self.scheme)
      .field("proxy", &self.proxy)
      .finish()
  }
}

impl WebAuthAsk {
  pub(crate) fn new(origin: String, host: String, port: i32, realm: String, scheme: String, proxy: bool, callback: AuthCallback) -> Self {
    WebAuthAsk {
      origin,
      host,
      port,
      realm,
      scheme,
      proxy,
      callback: Mutex::new(Some(callback)),
    }
  }

  fn take(&self) -> Option<AuthCallback> {
    self.callback.lock().ok().and_then(|mut callback| callback.take())
  }

  /// Answer with a username and a password.
  pub fn answer(&self, username: &str, password: &str) {
    if let Some(callback) = self.take() {
      callback.cont(Some(&CefString::from(username)), Some(&CefString::from(password)));
    }
  }

  /// Cancel: the page gets the server's refusal.
  pub fn cancel(&self) {
    if let Some(callback) = self.take() {
      callback.cancel();
    }
  }
}

impl Drop for WebAuthAsk {
  fn drop(&mut self) {
    self.cancel();
  }
}

/// An authentication request's hook. The ask is the application's to keep and answer later.
pub type WebAuthHook = dyn Fn(Arc<WebAuthAsk>) + Send + Sync + 'static;

/// The hook of a key that the page left alone: `true` when the application takes it, before Chromium's accelerators.
pub type WebKeyLeftHook = dyn Fn(&WebKey) -> bool + Send + Sync + 'static;

/// The hook of a browser that has really closed, on CEF's UI thread: after `Webview::try_close` only once its page let
/// it go (`beforeunload`).
pub type WebClosedHook = dyn Fn() + Send + Sync + 'static;

/// The application's hooks of a browser; each is optional.
#[derive(Clone, Default)]
pub struct WebContentHooks {
  pub key: Option<Arc<WebKeyHook>>,
  pub key_left: Option<Arc<WebKeyLeftHook>>,
  pub closed: Option<Arc<WebClosedHook>>,
  pub find_result: Option<Arc<WebFindHook>>,
  pub permission: Option<Arc<WebPermissionHook>>,
  pub auth: Option<Arc<WebAuthHook>>,
}

impl std::fmt::Debug for WebContentHooks {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter
      .debug_struct("WebContentHooks")
      .field("key", &self.key.is_some())
      .field("key_left", &self.key_left.is_some())
      .field("closed", &self.closed.is_some())
      .field("find_result", &self.find_result.is_some())
      .field("permission", &self.permission.is_some())
      .field("auth", &self.auth.is_some())
      .finish()
  }
}

/// The website settings (`RequestContext::set_website_setting`, removed with no value) a permission of this kind is
/// stored as besides its content settings: the location's, which Chromium keeps with its precision.
pub fn website_settings_of(kind: PermissionKind) -> Vec<ContentSettingTypes> {
  match kind {
    PermissionKind::Geolocation => vec![ContentSettingTypes::GEOLOCATION_WITH_OPTIONS],
    _ => Vec::new(),
  }
}

/// The content settings a granted permission of these kinds is stored as, for the application to reset
/// (`RequestContext::set_content_setting` with `DEFAULT`) when its grant was for once or is forgotten.
pub fn content_settings_of(kind: PermissionKind) -> Vec<ContentSettingTypes> {
  match kind {
    PermissionKind::Camera => vec![ContentSettingTypes::MEDIASTREAM_CAMERA],
    PermissionKind::Microphone => vec![ContentSettingTypes::MEDIASTREAM_MIC],
    // GEOLOCATION_WITH_OPTIONS is no plain content setting (setting it fails Chromium's check, a crash): it is a
    // website setting ([`website_settings_of`])
    PermissionKind::Geolocation => vec![ContentSettingTypes::GEOLOCATION],
    PermissionKind::Notifications => vec![ContentSettingTypes::NOTIFICATIONS],
    PermissionKind::ClipboardRead => vec![ContentSettingTypes::CLIPBOARD_READ_WRITE],
    _ => Vec::new(),
  }
}
