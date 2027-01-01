// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! MR Moqui patch: a browser the application closes without asking its page (`Webview::close_now`). On Linux a page with a
//! `beforeunload` still had its dialog after `close_browser(1)`, and the person could stay on a page whose account has gone.

use std::{cell::RefCell, collections::HashSet};

use cef::*;

std::thread_local! {
  /// The browsers closing now, by their CEF identifier, on CEF's UI thread.
  static CLOSING: RefCell<HashSet<i32>> = RefCell::default();
}

/// `browser` closes now: its page is not asked from here on.
pub(crate) fn closing(browser: i32) {
  CLOSING.with(|closing| closing.borrow_mut().insert(browser));
}

/// `browser` has closed.
pub(crate) fn closed(browser: i32) {
  CLOSING.with(|closing| closing.borrow_mut().remove(&browser));
}

fn is_closing(browser: Option<&mut Browser>) -> Option<&mut Browser> {
  browser.filter(|browser| CLOSING.with(|closing| closing.borrow().contains(&browser.identifier())))
}

wrap_jsdialog_handler! {
  pub struct TauriCefUnloadHandler;

  impl JsdialogHandler {
    /// The page of a browser closing now is left without a dialog; any other gets Chromium's.
    fn on_before_unload_dialog(
      &self,
      browser: Option<&mut Browser>,
      _message_text: Option<&CefString>,
      _is_reload: ::std::os::raw::c_int,
      callback: Option<&mut JsdialogCallback>,
    ) -> ::std::os::raw::c_int {
      match (is_closing(browser), callback) {
        (Some(_), Some(callback)) => {
          callback.cont(1, None);
          1
        }
        _ => 0,
      }
    }

    /// A dialog that was open already when the browser was to close now: it closes after it, whatever was answered.
    fn on_dialog_closed(&self, browser: Option<&mut Browser>) {
      if let Some(host) = is_closing(browser).and_then(|browser| browser.host()) {
        host.close_browser(1);
      }
    }
  }
}
