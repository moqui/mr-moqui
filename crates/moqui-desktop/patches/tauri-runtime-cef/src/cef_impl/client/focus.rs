// Copyright 2019-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! MR Moqui patch: when each browser view last took the keyboard, so that a window of several views gives it back to
//! the one that had it (`AppWindow::focus_browser_from_proxy` on X11, patches/README.md).

use std::sync::{
  Arc,
  atomic::{AtomicU64, Ordering},
};

use cef::*;

/// The turn of the last focus of any view; 0 is a view that never had the keyboard.
static TURN: AtomicU64 = AtomicU64::new(0);

wrap_focus_handler! {
  pub struct TauriCefFocusHandler {
    focus_turn: Arc<AtomicU64>,
  }

  impl FocusHandler {
    fn on_got_focus(&self, _browser: Option<&mut Browser>) {
      self
        .focus_turn
        .store(TURN.fetch_add(1, Ordering::Relaxed) + 1, Ordering::Relaxed);
    }
  }
}
