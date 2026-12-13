// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! MR Moqui patch: the browsers of a render process that hold web content, whose V8 contexts get no `window.ipc`
//! (SEC-CLI-131). The browser process marks such a browser in its `extra_info` (`webview.rs`); the render process keeps
//! its id from `on_browser_created` to `on_browser_destroyed`.
//!
//! Linux and Windows run the render processes from the app's own binary (`ipc.rs`). macOS runs them from the helper
//! apps, whose executable is built from `crates/moqui-desktop/cef-helper`, which compiles this file as a module of its
//! own (SEC-CLI-132), so it uses only `cef` and `std`.

use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};

use cef::*;

/// The key of a browser's `extra_info` that tells its render processes it holds web content.
pub(crate) const WEB_CONTENT_EXTRA_INFO: &str = "mr-moqui:web-content";

static WEB_CONTENT_BROWSERS: LazyLock<Mutex<HashSet<i32>>> = LazyLock::new(Mutex::default);

fn browsers() -> std::sync::MutexGuard<'static, HashSet<i32>> {
  WEB_CONTENT_BROWSERS
    .lock()
    .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// `RenderProcessHandler::on_browser_created`: keeps the browser when its `extra_info` says web content.
pub(crate) fn browser_created(browser: Option<&mut Browser>, extra_info: Option<&mut DictionaryValue>) {
  let web = extra_info
    .is_some_and(|info| info.bool(Some(&CefString::from(WEB_CONTENT_EXTRA_INFO))) != 0);
  if let (true, Some(browser)) = (web, browser) {
    browsers().insert(browser.identifier());
  }
}

/// `RenderProcessHandler::on_browser_destroyed`.
pub(crate) fn browser_destroyed(browser: Option<&mut Browser>) {
  if let Some(browser) = browser {
    browsers().remove(&browser.identifier());
  }
}

/// Whether the browser holds web content, so its contexts get no `window.ipc`.
pub(crate) fn is_web_content(browser: Option<&mut Browser>) -> bool {
  browser.is_some_and(|browser| browsers().contains(&browser.identifier()))
}
